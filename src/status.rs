use crate::core::Connector;
use openidea_plugin::{Error, HttpRequest, host, sse::EventStream};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    time::{Duration, Instant},
};

const API: &str = "http://127.0.0.1:7550/api/v1/environments";
const VIEW: &str = "release-card";
#[derive(Deserialize)]
struct Message {
    topic: String,
    session: String,
    action: String,
}

#[derive(Default)]
pub(crate) struct StatusBridge {
    sessions: HashMap<String, (String, Instant)>,
    environments: HashMap<String, Live>,
}
#[derive(Default)]
pub(crate) struct Status {
    cursor: Option<u64>,
    operations: BTreeMap<String, Value>,
    issues: Vec<Value>,
    resources: BTreeMap<(String, String), Value>,
    error: Option<String>,
}
#[derive(Default)]
struct Live {
    status: Status,
    stream: Option<EventStream>,
    retry_at: Option<Instant>,
    failures: u8,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    environment_id: String,
    event_cursor: u64,
    resources: Vec<Value>,
    active_operations: Vec<Value>,
    #[serde(default)]
    recent_issues: Vec<Value>,
}

fn endpoint(id: &str) -> Result<String, Error> {
    if id.is_empty() || id.len() > 512 || id == "." || id == ".." || id.chars().any(char::is_control) {
        return Err(Error::Invalid("Неверный ID окружения".into()));
    }
    let id: String = id
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    Ok(format!("{API}/{id}"))
}
fn get(url: String, accept: &str) -> HttpRequest {
    let mut r =
        HttpRequest::get(&url).header("Accept", accept).header("Authorization", "Bearer {{secret:oe-core-api-token}}");
    r.timeout_ms = Some(3500);
    r
}
impl Status {
    fn resource(&mut self, v: Value) {
        if let Some(kind) = v["kind"].as_str() {
            self.resources.insert((kind.into(), v["contourId"].as_str().unwrap_or("").into()), v);
        }
    }
    fn operation(&mut self, v: Value) {
        if let Some(id) = v["operationId"].as_str() {
            self.issues.retain(|op| op["operationId"] != id);
            if matches!(v["state"].as_str(), Some("Running" | "Queued")) {
                self.operations.insert(id.into(), v);
            } else {
                self.operations.remove(id);
                if matches!(v["state"].as_str(), Some("Failed" | "NeedsAttention")) {
                    self.issues.insert(0, v);
                    self.issues.truncate(10);
                }
            }
        }
    }
    pub fn issues(&self) -> &[Value] {
        &self.issues
    }
    pub fn resource_for(&self, kind: &str, contour: &str) -> Option<&Value> {
        self.resources.get(&(kind.to_owned(), contour.to_owned()))
    }
    pub fn operations(&self) -> impl Iterator<Item = &Value> {
        self.operations.values()
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn ready(&self) -> bool {
        self.cursor.is_some()
    }
}
impl Live {
    fn open(&mut self, core: &mut Connector, env: &str) -> Result<bool, Error> {
        core.ensure_status_connection()?;
        let base = endpoint(env)?;
        let mut changed = false;
        if self.status.cursor.is_none() {
            let response = host::fetch(&get(format!("{base}/status"), "application/json"))
                .inspect_err(|_| core.reconnect_status())?;
            if response.status == 401 {
                core.reconnect_status();
            }
            if response.status != 200 {
                return Err(Error::Failed(format!("Статус окружения: HTTP {}", response.status)));
            }
            let snap: Snapshot = serde_json::from_slice(&response.body).map_err(|e| Error::Invalid(e.to_string()))?;
            if snap.environment_id != env {
                return Err(Error::Invalid("Снимок другого окружения".into()));
            }
            self.status.issues = snap.recent_issues.into_iter().take(10).collect();
            self.status.resources.clear();
            self.status.operations.clear();
            for v in snap.resources {
                self.status.resource(v)
            }
            for v in snap.active_operations {
                self.status.operation(v)
            }
            self.status.cursor = Some(snap.event_cursor);
            changed = true;
        }
        let cursor = self.status.cursor.unwrap_or(0);
        let stream = host::fetch_stream(&get(format!("{base}/events?after={cursor}"), "text/event-stream"))
            .inspect_err(|_| core.reconnect_status())?;
        if stream.status() == 401 {
            core.reconnect_status();
        }
        match stream.status() {
            200 => {
                self.stream = Some(stream.events());
                self.failures = 0;
                self.retry_at = None;
                let recovered = self.status.error.take().is_some();
                Ok(changed || recovered)
            }
            409 | 410 => {
                self.status.cursor = None;
                Err(Error::Failed("Обновляем снимок окружения".into()))
            }
            n => Err(Error::Failed(format!("Подписка на изменения: HTTP {n}"))),
        }
    }
    fn advance(&mut self, core: &mut Connector, env: &str) -> Result<bool, Error> {
        if self.retry_at.is_some_and(|t| Instant::now() < t) {
            return Ok(false);
        }
        let Some(stream) = self.stream.as_mut() else { return self.open(core, env) };
        let mut changed = false;
        for _ in 0..24 {
            let Some(event) = stream.next(0)? else { break };
            if matches!(event.event.as_str(), "environment.changed" | "stream.reset") {
                self.status.cursor = None;
                self.stream = None;
                return Ok(true);
            }
            if event.event == "stream.error" {
                return Err(Error::Failed("Поток статусов прерван".into()));
            }
            let id = event
                .id
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or_else(|| Error::Invalid("Потерян курсор события".into()))?;
            if self.status.cursor.is_some_and(|prior| id <= prior) {
                continue;
            }
            let data: Value = serde_json::from_str(&event.data).map_err(|e| Error::Invalid(e.to_string()))?;
            if data.get("environmentId").and_then(Value::as_str).is_some_and(|v| v != env) {
                return Err(Error::Invalid("Событие другого окружения".into()));
            }
            match event.event.as_str() {
                "resource.changed" => {
                    self.status.resource(data);
                    changed = true
                }
                "operation.changed" => {
                    self.status.operation(data);
                    changed = true
                }
                _ => {}
            }
            self.status.cursor = Some(id);
        }
        if stream.is_done() {
            self.stream = None;
            self.retry_at = Some(Instant::now() + Duration::from_secs(1));
            self.status.error = Some("Связь с ядром прервана".into());
            changed = true
        }
        Ok(changed)
    }
}
impl StatusBridge {
    pub fn submitted(&mut self, env: &str, receipt: Value) {
        if let Some(live) = self.environments.get_mut(env) {
            live.status.operation(receipt);
            host::refresh_view(VIEW);
        }
    }

    pub fn status(&self, env: &str) -> Option<&Status> {
        self.environments.get(env).map(|state| &state.status)
    }
    pub fn message(
        &mut self,
        core: &mut Connector,
        read_env: impl FnOnce() -> Result<String, Error>,
        text: &str,
    ) -> Result<(), Error> {
        let Ok(msg) = serde_json::from_str::<Message>(text) else { return Ok(()) };
        if msg.topic != "live-page" || msg.session.len() > 80 || msg.session.is_empty() {
            return Ok(());
        }
        self.sessions.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(90));
        let env = match msg.action.as_str() {
            "close" => {
                self.sessions.remove(&msg.session);
                self.environments.retain(|id, _| self.sessions.values().any(|(env, _)| env == id));
                return Ok(());
            }
            "open" | "drain" => {
                let id = match self.sessions.get(&msg.session) {
                    Some((id, _)) if msg.action == "drain" => id.clone(),
                    _ => read_env()?,
                };
                self.sessions.insert(msg.session, (id.clone(), Instant::now()));
                id
            }
            _ => return Ok(()),
        };
        self.environments.retain(|id, _| self.sessions.values().any(|(env, _)| env == id));
        let live = self.environments.entry(env.to_owned()).or_default();
        let changed = match live.advance(core, &env) {
            Ok(changed) => changed,
            Err(error) => {
                live.stream = None;
                live.failures = live.failures.saturating_add(1).min(5);
                live.retry_at = Some(Instant::now() + Duration::from_millis(500 << live.failures));
                let message = error.to_string();
                let changed = live.status.error.as_ref() != Some(&message);
                live.status.error = Some(message);
                changed
            }
        };
        if changed {
            host::refresh_view(VIEW)
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::{HttpResponse, mock::MockHost};
    use serde_json::json;
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn reconnect_after_applied_id_and_reload_only_for_expired_cursor() {
        let host = MockHost::install().with_capabilities(&["net:127.0.0.1", "secrets"]);
        host.set_secret("oe-core-api-token", "fixture");
        let routes = Rc::new(RefCell::new(Vec::new()));
        let seen = routes.clone();
        host.on_fetch(move|r|{
            let mut seen=seen.borrow_mut();
            seen.push(r.url.split("/env/").last().unwrap().to_owned());
            let(status,body)=match seen.len(){
                1|4=>(200,json!({"environmentId":"env","eventCursor": if seen.len()==1 {7} else {15},"activeOperations":[],"resources":[]}).to_string()),
                2=>(200,"id: 11\nevent: operation.changed\ndata: {\"operationId\":\"work\",\"state\":\"NeedsAttention\",\"environmentId\":\"env\"}\n\n".into()),
                3=>(409,String::new()),
                _=>(200,String::new()),
            };
            Ok(HttpResponse{status,body:body.into_bytes(),..Default::default()})
        });
        let mut core = Connector::default();
        let mut live = Live::default();
        assert!(live.advance(&mut core, "env").unwrap());
        assert!(live.advance(&mut core, "env").unwrap());
        assert_eq!(live.status.issues()[0]["operationId"], "work");
        live.retry_at = None;
        assert!(live.advance(&mut core, "env").is_err());
        assert_eq!(live.status.cursor, None);
        assert!(live.advance(&mut core, "env").unwrap());
        assert!(live.status.issues().is_empty());
        assert_eq!(*routes.borrow(), ["status", "events?after=7", "events?after=11", "status", "events?after=15"]);
    }
}
