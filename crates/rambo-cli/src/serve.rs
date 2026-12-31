use axum::{extract::{Path as AxPath, Query, State}, http::{HeaderMap, StatusCode}, response::sse::{Event, Sse}, routing::{get, post}, Json, Router};
use futures_util::stream::Stream;
use rambo_agent::{Agent, AgentEvent, QuestionAnswer, QuestionProvider, QuestionRequest, Tool, ToolContext, ToolResult};
use rambo_ai::{FallbackProvider, OpenAiProvider, Provider};
use rambo_host::permissions::{classify_tool, decide, Decision, PermissionRule};
use rambo_host::{Host, Paths, Settings, TrustStore, default_project, ensure_project};
use rambo_session::{Session, list_sessions, session_dir, title_of};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, convert::Infallible, path::PathBuf, sync::{Arc, Mutex}};
use tokio::sync::{mpsc, oneshot};

#[derive(Clone)]
struct AppState {
    token: Option<String>,
    runs: Arc<Mutex<HashMap<String, RunHandle>>>,
}

struct RunHandle {
    steer_tx: mpsc::UnboundedSender<String>,
    followup_tx: mpsc::UnboundedSender<String>,
    task: tokio::task::AbortHandle,
    pending_permissions: Arc<Mutex<HashMap<String, oneshot::Sender<Decision>>>>,
    pending_questions: Arc<Mutex<HashMap<String, oneshot::Sender<Option<QuestionAnswer>>>>>,
}

#[derive(Deserialize)] struct SessionsQuery { project: Option<String>, session: Option<String> }
#[derive(Deserialize)] struct CreateSessionReq { project: Option<String> }
#[derive(Deserialize)] struct ForkReq { session: String, project: Option<String> }
#[derive(Deserialize)] struct PromptReq { project: Option<String>, session: Option<String>, prompt: String, yes: Option<bool>, mode: Option<String> }
#[derive(Deserialize)] struct SteerReq { text: String }
#[derive(Deserialize)] struct PermAnswerReq { decision: String }
#[derive(Deserialize)] struct QuestionAnswerReq {
    #[serde(default)]
    selected: Vec<String>,
    #[serde(default)]
    custom: Option<String>,
    #[serde(default)]
    answer: Option<String>,
    #[serde(default)]
    cancelled: Option<bool>,
}
#[derive(Deserialize)] struct ConfigReq { model: Option<String>, base_url: Option<String>, api_key: Option<String>, auto_approve: Option<bool> }
#[derive(Serialize)] struct ApiErr { error: String }

fn err(code: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<ApiErr>) { (code, Json(ApiErr { error: msg.into() })) }

fn auth(headers: &HeaderMap, state: &AppState) -> Result<(), (StatusCode, Json<ApiErr>)> {
    let Some(expected) = &state.token else { return Ok(()); };
    let ok = headers.get("authorization").and_then(|v| v.to_str().ok()).map(|v| v == format!("Bearer {expected}")).unwrap_or(false);
    if ok { Ok(()) } else { Err(err(StatusCode::UNAUTHORIZED, "unauthorized")) }
}

fn resolve_project(project: Option<String>) -> PathBuf {
    let p = project.map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| default_project()));
    ensure_project(&p).unwrap_or_else(|_| { let _ = std::fs::create_dir_all(&p); p })
}

async fn load_host(project: &std::path::Path) -> Host {
    let paths = Paths::default();
    let trusted = TrustStore::load(&paths).is_trusted(project);
    Host::load(paths, project, trusted).await
}
fn provider_from_settings(host: &Host) -> Arc<dyn Provider> {
    let chain = host.settings.provider_chain(&host.paths);
    let entries: Vec<rambo_ai::ChainEntry> = chain.into_iter().map(|p| rambo_ai::ChainEntry {
        name: p.name, model: p.model,
        provider: Arc::new(OpenAiProvider::new(p.base_url, p.api_key)) as Arc<dyn Provider>,
    }).collect();
    Arc::new(FallbackProvider::new(entries)) as Arc<dyn Provider>
}
fn model_from_settings(host: &Host) -> String {
    host.settings.provider_chain(&host.paths).first().map(|p| p.model.clone()).unwrap_or_else(|| host.settings.model.clone())
}
fn open_or_create(project: &std::path::Path, paths: &Paths, session: Option<String>) -> Session {
    if let Some(p) = session { if let Ok(s)=Session::open(std::path::Path::new(&p)) { return s; } }
    let dir = session_dir(&paths.root, project);
    if let Some(p) = list_sessions(&paths.root, project).into_iter().next() { if let Ok(s)=Session::open(&p) { return s; } }
    Session::create(&dir, project).unwrap_or_else(|_| Session::create_in_memory(project.to_string_lossy().into_owned()))
}

struct ApiPermTool {
    inner: Arc<dyn Tool>,
    rules: Vec<PermissionRule>,
    yes: bool,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<Decision>>>>,
    events: mpsc::UnboundedSender<String>,
    run_id: String,
}
#[async_trait::async_trait]
impl Tool for ApiPermTool {
    fn def(&self) -> rambo_ai::ToolDef { self.inner.def() }
    fn sequential(&self) -> bool { self.inner.sequential() }
    async fn execute(&self, args: &serde_json::Value, ctx: &ToolContext) -> ToolResult {
        let name = self.inner.def().name;
        let (action, resource) = classify_tool(&name, args);
        match decide(&self.rules, &action, &resource) {
            Decision::Allow => self.inner.execute(args, ctx).await,
            Decision::Deny => ToolResult::err(format!("permission denied: {name}")),
            Decision::Ask => {
                if self.yes { return self.inner.execute(args, ctx).await; }
                let (tx, rx) = oneshot::channel();
                let id = uuid::Uuid::new_v4().to_string();
                self.pending.lock().unwrap().insert(id.clone(), tx);
                let _ = self.events.send(serde_json::json!({"type":"permission_request","run_id":self.run_id,"id":id,"tool":name,"args":args}).to_string());
                match tokio::time::timeout(std::time::Duration::from_secs(300), rx).await {
                    Ok(Ok(Decision::Allow)) => self.inner.execute(args, ctx).await,
                    Ok(Ok(Decision::Deny)) => ToolResult::err(format!("permission denied: {name}")),
                    _ => ToolResult::err(format!("permission timeout: {name}")),
                }
            }
        }
    }
}

fn wrap_tools(tools: Vec<Arc<dyn Tool>>, rules: Vec<PermissionRule>, yes: bool, pending: Arc<Mutex<HashMap<String, oneshot::Sender<Decision>>>>, events: mpsc::UnboundedSender<String>, run_id: String) -> Vec<Arc<dyn Tool>> {
    tools.into_iter().map(|t| Arc::new(ApiPermTool { inner: t, rules: rules.clone(), yes, pending: pending.clone(), events: events.clone(), run_id: run_id.clone() }) as Arc<dyn Tool>).collect()
}

struct ApiQuestionProvider {
    run_id: String,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<Option<QuestionAnswer>>>>>,
    events: mpsc::UnboundedSender<String>,
}

#[async_trait::async_trait]
impl QuestionProvider for ApiQuestionProvider {
    async fn ask(&self, request: QuestionRequest) -> Option<QuestionAnswer> {
        let id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id.clone(), tx);
        let options: Vec<serde_json::Value> = request
            .options
            .iter()
            .map(|o| serde_json::json!({"label": o.label, "description": o.description}))
            .collect();
        let _ = self.events.send(
            serde_json::json!({
                "type": "question_request",
                "run_id": self.run_id,
                "id": id,
                "header": request.header,
                "question": request.question,
                "options": options,
                "multiple": request.multiple,
                "allow_custom": request.allow_custom
            })
            .to_string(),
        );
        let answer = match tokio::time::timeout(tokio::time::Duration::from_secs(600), rx).await {
            Ok(Ok(a)) => a,
            _ => None,
        };
        self.pending.lock().unwrap().remove(&id);
        answer
    }
}

fn mode_instruction(mode: Option<&str>) -> &'static str {
    match mode.unwrap_or("build") {
        "review" => "Mode: REVIEW. Prioritize finding bugs, regressions, risks, and missing tests. Do not make code changes unless asked.",
        "debug" => "Mode: DEBUG. Reproduce the issue, isolate root cause, apply the smallest fix, and verify.",
        _ => "Mode: BUILD. Implement changes directly, verify them, and keep edits minimal and correct.",
    }
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({"ok": true, "name": "rambo", "version": crate::VERSION}))
}

async fn get_config(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiErr>)> {
    auth(&headers, &state)?;
    let s = Settings::load(&Paths::default());
    Ok(Json(serde_json::json!({"model":s.model,"base_url":s.base_url,"has_api_key":s.api_key.as_deref().unwrap_or("").len()>0,"auto_approve":s.auto_approve,"providers":s.providers})))
}

async fn set_config(State(state): State<AppState>, headers: HeaderMap, Json(req): Json<ConfigReq>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiErr>)> {
    auth(&headers, &state)?;
    let mut s = Settings::load(&Paths::default());
    if let Some(v)=req.model { s.model=v.clone(); if let Some(p)=s.providers.first_mut(){p.model=v;} }
    if let Some(v)=req.base_url { s.base_url=v.clone(); if let Some(p)=s.providers.first_mut(){p.base_url=v;} }
    if let Some(v)=req.api_key { s.api_key=Some(v.clone()); if let Some(p)=s.providers.first_mut(){p.api_key=Some(v);} }
    if let Some(v)=req.auto_approve { s.auto_approve=v; }
    s.save(&Paths::default()).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({"ok":true})))
}

async fn list_sessions_api(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<SessionsQuery>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiErr>)> {
    auth(&headers, &state)?;
    let project = resolve_project(q.project);
    let paths = Paths::default();
    let items: Vec<serde_json::Value> = list_sessions(&paths.root, &project).into_iter().map(|p| serde_json::json!({"path":p.display().to_string(),"title":title_of(&p)})).collect();
    Ok(Json(serde_json::json!({"project":project,"sessions":items})))
}

async fn create_session_api(State(state): State<AppState>, headers: HeaderMap, Json(req): Json<CreateSessionReq>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiErr>)> {
    auth(&headers, &state)?;
    let project = resolve_project(req.project);
    let paths = Paths::default();
    let dir = session_dir(&paths.root, &project);
    let sess = Session::create(&dir, &project).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({"project":project,"session":sess.path.map(|p|p.display().to_string()),"id":sess.header.id})))
}

async fn get_session_messages(State(state): State<AppState>, headers: HeaderMap, Query(q): Query<SessionsQuery>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiErr>)> {
    auth(&headers, &state)?;
    let path = q.session.ok_or_else(|| err(StatusCode::BAD_REQUEST, "session required"))?;
    let sess = Session::open(std::path::Path::new(&path)).map_err(|e| err(StatusCode::NOT_FOUND, e.to_string()))?;
    let msgs: Vec<serde_json::Value> = sess.context_messages().iter().map(|m| serde_json::to_value(m).unwrap_or(serde_json::json!(null))).collect();
    Ok(Json(serde_json::json!({"session":path,"title":sess.title(),"messages":msgs})))
}

async fn fork_session_api(State(state): State<AppState>, headers: HeaderMap, Json(req): Json<ForkReq>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiErr>)> {
    auth(&headers, &state)?;
    let sess = Session::open(std::path::Path::new(&req.session)).map_err(|e| err(StatusCode::NOT_FOUND, e.to_string()))?;
    let project = resolve_project(req.project.or(Some(sess.header.cwd.clone())));
    let paths = Paths::default();
    let dir = session_dir(&paths.root, &project);
    let ts = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let id = uuid::Uuid::new_v4().to_string();
    let path = dir.join(format!("{ts}_{}.jsonl", &id[..8]));
    let forked = sess.fork(&path).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({"project":project,"session":forked.path.map(|p|p.display().to_string()),"parent":req.session})))
}

async fn cancel_run(State(state): State<AppState>, headers: HeaderMap, AxPath(id): AxPath<String>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiErr>)> {
    auth(&headers, &state)?;
    let runs = state.runs.lock().unwrap();
    if let Some(run) = runs.get(&id) { run.task.abort(); Ok(Json(serde_json::json!({"ok":true}))) }
    else { Err(err(StatusCode::NOT_FOUND, "run not found")) }
}
async fn steer_run(State(state): State<AppState>, headers: HeaderMap, AxPath(id): AxPath<String>, Json(req): Json<SteerReq>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiErr>)> {
    auth(&headers, &state)?; let runs = state.runs.lock().unwrap();
    if let Some(run)=runs.get(&id){ let _=run.steer_tx.send(req.text); Ok(Json(serde_json::json!({"ok":true})))} else { Err(err(StatusCode::NOT_FOUND,"run not found")) }
}
async fn followup_run(State(state): State<AppState>, headers: HeaderMap, AxPath(id): AxPath<String>, Json(req): Json<SteerReq>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiErr>)> {
    auth(&headers, &state)?; let runs = state.runs.lock().unwrap();
    if let Some(run)=runs.get(&id){ let _=run.followup_tx.send(req.text); Ok(Json(serde_json::json!({"ok":true})))} else { Err(err(StatusCode::NOT_FOUND,"run not found")) }
}
async fn answer_permission(State(state): State<AppState>, headers: HeaderMap, AxPath((run_id, perm_id)): AxPath<(String,String)>, Json(req): Json<PermAnswerReq>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiErr>)> {
    auth(&headers, &state)?;
    let runs = state.runs.lock().unwrap();
    let run = runs.get(&run_id).ok_or_else(|| err(StatusCode::NOT_FOUND,"run not found"))?;
    let tx = run.pending_permissions.lock().unwrap().remove(&perm_id).ok_or_else(|| err(StatusCode::NOT_FOUND,"permission not found"))?;
    let decision = match req.decision.as_str() { "allow"|"always"|"yes" => Decision::Allow, _ => Decision::Deny };
    let _ = tx.send(decision);
    Ok(Json(serde_json::json!({"ok":true})))
}

async fn answer_question(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxPath((run_id, question_id)): AxPath<(String, String)>,
    Json(req): Json<QuestionAnswerReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiErr>)> {
    auth(&headers, &state)?;
    let tx = {
        let runs = state.runs.lock().unwrap();
        let run = runs
            .get(&run_id)
            .ok_or_else(|| err(StatusCode::NOT_FOUND, "run not found"))?;
        run.pending_questions
            .lock()
            .unwrap()
            .remove(&question_id)
            .ok_or_else(|| err(StatusCode::NOT_FOUND, "question not found"))?
    };
    let answer = if req.cancelled.unwrap_or(false) {
        None
    } else {
        let custom = req
            .custom
            .or(req.answer)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Some(QuestionAnswer {
            selected: req.selected,
            custom,
        })
    };
    let _ = tx.send(answer);
    Ok(Json(serde_json::json!({"ok": true})))
}

async fn prompt_api(State(state): State<AppState>, headers: HeaderMap, Json(req): Json<PromptReq>) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, (StatusCode, Json<ApiErr>)> {
    auth(&headers, &state)?;
    let project = resolve_project(req.project);
    let session_path = req.session;
    let yes = req.yes.unwrap_or(false);
    let prompt = req.prompt;
    let mode = req.mode;
    let (tx, rx) = mpsc::unbounded_channel::<String>();
    let run_id = uuid::Uuid::new_v4().to_string();
    let (steer_tx, steer_rx) = mpsc::unbounded_channel::<String>();
    let (followup_tx, followup_rx) = mpsc::unbounded_channel::<String>();
    let pending = Arc::new(Mutex::new(HashMap::new()));
    let pending_for_task = pending.clone();
    let pending_questions = Arc::new(Mutex::new(HashMap::new()));
    let pending_questions_for_task = pending_questions.clone();
    let pending_questions_handle = pending_questions.clone();
    let runs = state.runs.clone();
    let run_id2 = run_id.clone();
    let _ = tx.send(serde_json::json!({"type":"run_started","run_id":run_id,"project":project}).to_string());
    let task = tokio::spawn(async move {
        let pending = pending_for_task;
        let pending_questions = pending_questions_for_task;
        let mut host = load_host(&project).await;
        if !host.settings.has_provider() {
            let _ = tx.send(serde_json::json!({"type":"error","error":"No provider configured. Run /connect in the Rambo TUI to set one."}).to_string());
            let _ = tx.send(serde_json::json!({"type":"done","final_text":""}).to_string());
            runs.lock().unwrap().remove(&run_id2);
            return;
        }
        if !host.settings.has_model() {
            let _ = tx.send(serde_json::json!({"type":"error","error":"No model selected. Run /model in the Rambo TUI to choose one."}).to_string());
            let _ = tx.send(serde_json::json!({"type":"done","final_text":""}).to_string());
            runs.lock().unwrap().remove(&run_id2);
            return;
        }
        host.ctx.subagent = Some(host.subagent_runner(yes));
        host.tools = wrap_tools(host.tools.clone(), host.settings.permissions.clone(), yes || host.settings.auto_approve, pending.clone(), tx.clone(), run_id2.clone());
        host.ctx.question = Some(Arc::new(ApiQuestionProvider {
            run_id: run_id2.clone(),
            pending: pending_questions,
            events: tx.clone(),
        }));
        let expanded = match crate::tui::attachments::expand_with_images(&project, &prompt) {
            Ok(v) => v,
            Err(e) => {
                let _ = tx.send(serde_json::json!({"type":"error","error":e}).to_string());
                let _ = tx.send(serde_json::json!({"type":"done","final_text":""}).to_string());
                runs.lock().unwrap().remove(&run_id2);
                return;
            }
        };
        let mut sess = open_or_create(&project, &host.paths, session_path);
        let provider = provider_from_settings(&host);
        let model = model_from_settings(&host);
        let system = format!("{}\n\n## Active mode\n{}\n", host.system_prompt(), mode_instruction(mode.as_deref()));
        let mut agent = Agent::new(provider, model, system).with_tools(host.tools.clone());
        agent.verify = Some(Arc::new(rambo_host::verify::ProjectVerify::new(project.clone())));
        let _ = super::configure_agent_for_prompt(&host, &prompt, mode.as_deref(), &mut agent);
        agent.messages = sess.context_messages();
        let (atx, mut arx) = mpsc::unbounded_channel::<AgentEvent>();
        let tx2 = tx.clone();
        let forward = tokio::spawn(async move {
            while let Some(ev) = arx.recv().await {
                let payload = match &ev {
                    AgentEvent::TextDelta(d) => serde_json::json!({"type":"text_delta","text":d}),
                    AgentEvent::ThinkingDelta(d) => serde_json::json!({"type":"thinking_delta","text":d}),
                    AgentEvent::ToolStart { name, arguments, .. } => serde_json::json!({"type":"tool_start","name":name,"args":arguments}),
                    AgentEvent::ToolEnd { name, is_error, content, .. } => serde_json::json!({"type":"tool_end","name":name,"is_error":is_error,"content":content}),
                    AgentEvent::ProviderFallback { from,to,error } => serde_json::json!({"type":"fallback","from":from,"to":to,"error":error}),
                    AgentEvent::VerifyFailed(msg) => serde_json::json!({"type":"verify_failed","message":msg}),
                    AgentEvent::Done { final_text } => serde_json::json!({"type":"done","final_text":final_text}),
                    AgentEvent::Error(e) => serde_json::json!({"type":"error","error":e}),
                    AgentEvent::Compacted { before_tokens, after_tokens } => serde_json::json!({"type":"compacted","before":before_tokens,"after":after_tokens}),
                    AgentEvent::TurnEnd { usage } => serde_json::json!({"type":"turn_end","input_tokens":usage.input_tokens,"output_tokens":usage.output_tokens}),
                    _ => continue,
                };
                let _ = tx2.send(payload.to_string());
            }
        });
        let _ = sess.append_message(rambo_ai::Message::user_with_images(
            expanded.text.clone(),
            expanded.images.clone(),
        ));
        let _ = agent
            .run_with_steering_and_followup_images(
                &expanded.text,
                expanded.images,
                &host.ctx,
                Some(&atx),
                Some(steer_rx),
                Some(followup_rx),
            )
            .await;
        drop(atx);
        let _ = forward.await;
        if let Some(rambo_ai::Message::Assistant { content, tool_calls }) = agent.messages.iter().rev().find(|m| matches!(m, rambo_ai::Message::Assistant { .. })).cloned() {
            let _ = sess.append_message(rambo_ai::Message::Assistant { content, tool_calls });
        }
        let _ = tx.send(serde_json::json!({"type":"session_saved","session":sess.path.map(|p| p.display().to_string())}).to_string());
        runs.lock().unwrap().remove(&run_id2);
    });
    state.runs.lock().unwrap().insert(run_id.clone(), RunHandle {
        steer_tx,
        followup_tx,
        task: task.abort_handle(),
        pending_permissions: pending.clone(),
        pending_questions: pending_questions_handle,
    });
    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|msg| (Ok::<_, Infallible>(Event::default().data(msg)), rx)) });
    Ok(Sse::new(stream))
}

pub async fn serve(addr: String) {
    let token = std::env::var("RAMBO_API_TOKEN").ok().filter(|s| !s.trim().is_empty());
    let state = AppState { token, runs: Arc::new(Mutex::new(HashMap::new())) };
    let app = Router::new()
        .route("/health", get(health))
        .route("/config", get(get_config).post(set_config))
        .route("/sessions", get(list_sessions_api).post(create_session_api))
        .route("/sessions/messages", get(get_session_messages))
        .route("/sessions/fork", post(fork_session_api))
        .route("/sessions/prompt", post(prompt_api))
        .route("/runs/{id}/cancel", post(cancel_run))
        .route("/runs/{id}/steer", post(steer_run))
        .route("/runs/{id}/followup", post(followup_run))
        .route("/runs/{run_id}/permissions/{perm_id}/answer", post(answer_permission))
        .route("/runs/{run_id}/questions/{question_id}/answer", post(answer_question))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind");
    eprintln!("rambo serve listening on http://{addr}");
    axum::serve(listener, app).await.expect("serve");
}
