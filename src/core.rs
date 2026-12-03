//! IDE transport only; application operations execute in oe-core.
use openidea_plugin::{Error, HttpRequest, Invocation, host};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const ENDPOINT: &str = "http://127.0.0.1:7550/mcp";
#[derive(Default)]
pub(crate) struct Connector {
    connected: bool,
    configured: bool,
    status_needs_discovery: bool,
}
impl Connector {
    pub(crate) fn ensure_status_connection(&mut self) -> Result<(), Error> {
        if !self.status_needs_discovery && host::secret_is_set("oe-core-api-token") { return Ok(()) }
        self.connect()?;
        self.status_needs_discovery = false;
        Ok(())
    }
    pub(crate) fn reconnect_status(&mut self) {
        self.connected = false;
        self.configured = false;
        self.status_needs_discovery = true;
    }
    pub fn invalidate(&mut self) {
        self.configured = false;
    }
    fn connect(&mut self) -> Result<(), Error> {
        if self.connected {
            return Ok(());
        }
        let _task = host::begin_task("Подключение ядра Восточного экспресса", false);
        let executable = match host::setting_string("oeCoreExecutable").filter(|p| !p.trim().is_empty()) {
            Some(path) => path,
            None => {
                let root = host::fs::plugin_dir()?;
                let path = format!("{root}/oe-core-{}.exe", env!("OE_CORE_BUNDLE_HASH"));
                let filename = format!("oe-core-{}.exe", env!("OE_CORE_BUNDLE_HASH"));
                if !host::fs::read_dir(&root)?.iter().any(|entry| entry.name == filename) {
                    host::fs::write_bytes(
                        &path,
                        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/native/oe-core.exe")),
                    )?;
                }
                path
            }
        };
        let output=host::run_process("powershell",&["-NoProfile".into(),"-NonInteractive".into(),"-Command".into(),"$ErrorActionPreference='Stop'; $p=[Console]::In.ReadToEnd() | ConvertFrom-Json; & $p.executable connect; exit $LASTEXITCODE".into()],Some(&json!({"executable":executable}).to_string()))?;
        if output.status != Some(0) {
            return Err(Error::Failed(format!("Не удалось запустить ядро: {}", output.stderr)));
        }
        let discovery: Value = serde_json::from_str(output.stdout.trim())
            .map_err(|_| Error::Failed("Неверный ответ подключения ядра".into()))?;
        if discovery["endpoint"] != ENDPOINT {
            return Err(Error::Invalid("Неожиданный адрес ядра".into()));
        }
        host::secret_set(
            "oe-core-api-token",
            discovery["token"].as_str().ok_or_else(|| Error::Invalid("Нет токена ядра".into()))?,
        )?;
        self.rpc("initialize",json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"minerva-east-express","version":env!("CARGO_PKG_VERSION")}}),false)?;
        self.rpc("notifications/initialized", json!({}), false)?;
        // Preserve delivery receipts before any request can create an external operation.
        for prefix in ["site/plan/", "site/hotfix/", "site/query/"] {
            for key in host::storage::keys(prefix)? {
                let value = host::storage::get(&key)?.ok_or_else(|| Error::Failed("Запись миграции исчезла".into()))?;
                self.invoke("core_import_records", json!({key:value}), false)?;
            }
        }
        self.connected = true;
        Ok(())
    }
    fn rpc(&self, method: &str, params: Value, configuration: bool) -> Result<Value, Error> {
        let mut message = json!({"jsonrpc":"2.0","method":method,"params":params});
        if !method.starts_with("notifications/") {
            message["id"] = json!(1);
        }
        let mut request = HttpRequest::post(ENDPOINT, message.to_string().into_bytes())
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2025-11-25")
            .header("Authorization", "Bearer {{secret:oe-core-api-token}}");
        request.timeout_ms = Some(30000);
        if configuration {
            for (secret, header) in
                [("oe-user-password", "X-OE-User-Password"), ("tasks-mcp-token", "X-OE-Tasks-Token")]
            {
                if host::secret_is_set(secret) {
                    request = request.header(header, &format!("{{{{secret:{secret}}}}}"));
                }
            }
        }
        let response = host::fetch(&request)?;
        if response.status == 202 {
            return Ok(Value::Null);
        }
        if response.status != 200 {
            return Err(Error::Failed(format!("OE Core: HTTP {}. Запрос не повторялся.", response.status)));
        }
        let reply: Value = serde_json::from_slice(&response.body).map_err(|e| Error::Failed(e.to_string()))?;
        if let Some(error) = reply.get("error") {
            return Err(Error::Failed(error.to_string()));
        }
        reply.get("result").cloned().ok_or_else(|| Error::Failed("Нет результата MCP".into()))
    }
    fn invoke(&self, name: &str, args: Value, configuration: bool) -> Result<Value, Error> {
        let result = self.rpc("tools/call", json!({"name":name,"arguments":args}), configuration)?;
        if result["isError"] == true {
            let text = result["content"][0]["text"].as_str().unwrap_or("Ошибка ядра");
            let message = serde_json::from_str::<Value>(text)
                .ok()
                .and_then(|v| v["message"].as_str().map(str::to_owned))
                .unwrap_or_else(|| text.into());
            return Err(Error::Failed(message));
        }
        if let Some(value) = result.get("structuredContent") {
            return Ok(value.clone());
        }
        serde_json::from_str(
            result["content"][0]["text"].as_str().ok_or_else(|| Error::Failed("Нет содержимого результата".into()))?,
        )
        .map_err(|e| Error::Failed(e.to_string()))
    }
    pub fn call(&mut self, name: &str, args: Value) -> Result<Value, Error> {
        self.connect()?;
        if !self.configured {
            let login = host::setting_string("oednLogin")
                .filter(|v| !v.trim().is_empty())
                .or_else(|| host::setting_string("oeUserLogin"))
                .unwrap_or_default();
            let endpoint =
                host::setting_string("tasksMcpEndpoint").unwrap_or_else(|| "https://mcp.oe-it.ru/proxy/".into());
            self.invoke("core_configure", json!({"login":login,"tasksEndpoint":endpoint}), true)?;
            self.configured = true;
        }
        self.invoke(name, args, false)
    }
    fn typed<T: DeserializeOwned>(&mut self, name: &str, args: Value) -> Result<T, Error> {
        serde_json::from_value(self.call(name, args)?).map_err(|e| Error::Failed(e.to_string()))
    }
    pub fn environments(&mut self, ctx: &Invocation) -> Result<Vec<crate::environments::CoreEnvironment>, Error> {
        let project = ctx.project().ok_or("Откройте рабочую папку окружений")?;
        self.typed("environments_list", json!({"root": project.root()?}))
    }
    pub fn list_processes(&mut self, _: &Invocation) -> Result<Vec<crate::environments::Process>, Error> {
        self.typed("list_processes", json!({}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::{HttpResponse, ProcessOutput, mock::MockHost};
    #[test]
    fn connects_configures_and_forwards_without_repeating_a_failed_operation() {
        let mock =
            MockHost::install().with_capabilities(&["storage", "secrets", "process:powershell", "net:127.0.0.1"]);
        mock.set_setting("oeCoreExecutable", r#""C:/core/oe-core.exe""#);
        mock.declare_secret("oe-core-api-token");
        mock.set_secret("oe-user-password", "password");
        mock.set_secret("tasks-mcp-token", "token");
        mock.on_process("powershell", |_, stdin| {
            assert!(stdin.unwrap().contains("C:/core/oe-core.exe"));
            Ok(ProcessOutput {
                status: Some(0),
                stdout: json!({"endpoint":ENDPOINT,"token":"local-api-token"}).to_string(),
                stderr: String::new(),
            })
        });
        mock.on_fetch(|request| {
            assert_eq!(request.url, ENDPOINT);
            let message: Value = serde_json::from_slice(request.body.as_ref().unwrap()).unwrap();
            let result = match message["method"].as_str().unwrap() {
                "initialize" => json!({"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}),
                "notifications/initialized" => return Ok(HttpResponse { status: 202, ..Default::default() }),
                "tools/call" => match message["params"]["name"].as_str().unwrap() {
                    "core_configure" => json!({"structuredContent":{"configured":true}}),
                    "site_hotfix_create" => {
                        json!({"isError":true,"content":[{"type":"text","text":"delivery unknown"}]})
                    }
                    _ => panic!("unexpected call"),
                },
                _ => panic!("unexpected method"),
            };
            Ok(HttpResponse {
                status: 200,
                body: json!({"jsonrpc":"2.0","id":1,"result":result}).to_string().into_bytes(),
                ..Default::default()
            })
        });
        let mut connector = Connector::default();
        let error = connector.call("site_hotfix_create", json!({"operationId":"unchanged"})).unwrap_err();
        assert!(error.to_string().contains("delivery unknown"), "{error:?}");
        assert_eq!(mock.requests().len(), 4);
        let last: Value = serde_json::from_slice(mock.requests()[3].body.as_ref().unwrap()).unwrap();
        assert_eq!(last["params"]["arguments"]["operationId"], "unchanged");
    }
}
