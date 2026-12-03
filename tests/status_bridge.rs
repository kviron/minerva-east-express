use minerva_east_express::EastExpress;
use openidea_plugin::{
    HttpResponse,
    mock::MockHost,
    views::{Body, ViewEvent, Views},
};
use serde_json::{Value, json};

#[test]
fn metadata_update_uses_the_observed_environment_and_configuration() {
    let mock = MockHost::install().with_capabilities(&[
        "editor.read",
        "project.read",
        "storage",
        "secrets",
        "net:127.0.0.1",
        "process:powershell",
    ]);
    mock.set_setting("oeCoreExecutable", r#""C:/core/oe-core.exe""#);
    mock.declare_secret("oe-core-api-token");
    mock.set_secret("oe-core-api-token", "fixture");
    mock.on_process("powershell", |_, _| {
        Ok(openidea_plugin::ProcessOutput {
            status: Some(0),
            stdout: json!({"endpoint":"http://127.0.0.1:7550/mcp","token":"fixture"}).to_string(),
            stderr: String::new(),
        })
    });
    mock.on_fetch(|r| {
        let body = if r.url.ends_with("/status") {
            json!({"environmentId":"alpha","eventCursor":7,"activeOperations":[],"resources":[
                {"kind":"binaries","state":"ready","details":{"installed":"2026_12_01(11_22)_3_6_50_7515",
                    "recommended":"2026_12_02(10_00)_3_6_50_7516","comparison":"available"}},
                {"kind":"svn","state":"ready","checkedAt":1234,"details":{"revision":10,"repositoryRevision":31,
                    "incoming":6,"incomingCommits":2,"conflicts":0,"metadataRevision":17}}
            ]})
            .to_string()
        } else if r.url.ends_with("/events?after=7") {
            String::new()
        } else {
            assert!(r.url.ends_with("/mcp"));
            let msg: Value = serde_json::from_slice(r.body.as_ref().unwrap()).unwrap();
            let result = match msg["method"].as_str().unwrap() {
                "initialize" => json!({}),
                "notifications/initialized" => return Ok(HttpResponse { status: 202, ..Default::default() }),
                "tools/call" => match msg["params"]["name"].as_str().unwrap() {
                    "core_configure" => json!({"structuredContent":{}}),
                    "environments_list" => json!({"content":[{"type":"text","text":json!([{
                        "id":"alpha","name":"A","directory":"/project/alpha","present":true,
                        "has_client_32":false,"has_client_64":false}]).to_string()}]}),
                    "svn_update_start" => {
                        let args = &msg["params"]["arguments"];
                        assert_eq!(
                            args["request"],
                            json!({"environment_id":"alpha","expected_metadata_revision":17,
                            "path":"","revision":null})
                        );
                        uuid::Uuid::parse_str(args["operationId"].as_str().unwrap()).unwrap();
                        json!({"structuredContent":{"operationId":args["operationId"],"environmentId":"alpha",
                            "state":"Running","phase":"Preparing","kind":"svn.update"}})
                    }
                    other => panic!("unexpected tool {other}"),
                },
                other => panic!("unexpected method {other}"),
            };
            json!({"jsonrpc":"2.0","id":1,"result":result}).to_string()
        };
        Ok(HttpResponse { status: 200, body: body.into_bytes(), ..Default::default() })
    });
    let mut plugin = EastExpress::default();
    mock.open_editor("/project/alpha.oe-release", "json", r#"{"title":"Релиз 3.6","id":"alpha"}"#, &[]);
    let ctx = mock.invocation();
    let render = |p: &mut EastExpress| {
        let Body::Other { data, .. } = p.render("release-card", None, &ctx).unwrap().body else { panic!() };
        serde_json::from_str::<Value>(&data).unwrap()
    };
    plugin
        .handle(
            "release-card",
            ViewEvent::Message(json!({"topic":"live-page","action":"open","session":"a"}).to_string()),
            &ctx,
        )
        .unwrap();
    let page = render(&mut plugin);
    assert_eq!(page["metadata"][1]["detail"], "3.6.50.7515");
    assert_eq!(page["metadata"][2]["detail"], "10");
    assert_eq!(page["metadataActions"]["revision"]["count"], 2);
    assert_eq!(page["metadataActions"]["build"]["label"], "Доступна сборка 3.6.50.7516");
    let click = || ViewEvent::Button("update-svn".into());
    plugin.handle("release-card", click(), &ctx).unwrap();
    assert!(render(&mut plugin)["metadataActions"]["revision"].is_null());
    assert!(plugin.handle("release-card", click(), &ctx).is_err());
}

#[test]
fn native_release_card_keeps_one_stream_and_applies_events_to_the_right_environment() {
    let mock = MockHost::install().with_capabilities(&["net:127.0.0.1", "secrets", "project.read", "editor.read"]);
    mock.set_secret("oe-core-api-token", "test-token");
    mock.on_fetch(|request| {
        let path = request.url.strip_prefix("http://127.0.0.1:7550/api/v1/environments/").unwrap();
        let (env, suffix) = path.split_once('/').unwrap();
        assert!(request.headers.iter().any(|(k,v)|k.eq_ignore_ascii_case("Authorization") && v=="Bearer test-token"));
        let body = if suffix == "status" {
            json!({"environmentId":env,"eventCursor":7,"activeOperations":[],"resources":[]}).to_string()
        } else {
            assert_eq!(suffix,"events?after=7");
            let payload=json!({"operationId":format!("op-{env}"),"kind":"svn.update","environmentId":env,"state":"Running","phase":env});
            format!("id: 8\nevent: operation.changed\ndata: {payload}\n\n")
        };
        Ok(HttpResponse {status:200,body:body.into_bytes(),..Default::default()})
    });
    let mut plugin = EastExpress::default();
    let open = |env: &str| {
        mock.open_editor(&format!("/project/{env}.oe-release"), "json", &json!({"title":env,"id":env}).to_string(), &[])
    };
    let render = |plugin: &mut EastExpress| {
        let Body::Other { kind, data } = plugin.render("release-card", None, &mock.invocation()).unwrap().body else {
            panic!("expected sectioned view")
        };
        assert_eq!(kind, "sections");
        serde_json::from_str::<Value>(&data).unwrap()
    };
    let event = |plugin: &mut EastExpress, action: &str, session: &str| {
        let text = json!({"topic":"live-page","action":action,"session":session}).to_string();
        plugin.handle("release-card", ViewEvent::Message(text), &mock.invocation()).unwrap();
    };
    open("A");
    let initial = render(&mut plugin);
    assert_eq!(initial["live"], true);
    assert_eq!(initial["activity"], "Получаем состояние окружения…");
    event(&mut plugin, "open", "card-a");
    event(&mut plugin, "open", "second-window-on-a");
    event(&mut plugin, "drain", "card-a");
    let a = render(&mut plugin);
    assert_eq!(a["activity"], "Обновление SVN · A");
    open("B");
    event(&mut plugin, "open", "card-b");
    event(&mut plugin, "drain", "card-b");
    assert_eq!(render(&mut plugin)["activity"], "Обновление SVN · B");
    assert_eq!(mock.requests().len(), 4);
    open("A");
    event(&mut plugin, "close", "card-a");
    assert_eq!(render(&mut plugin)["activity"], "Обновление SVN · A");
    event(&mut plugin, "close", "second-window-on-a");
    open("B");
    event(&mut plugin, "close", "card-b");
    assert_eq!(render(&mut plugin)["activity"], "Получаем состояние окружения…");
    assert!(!a.to_string().contains("test-token"));
}
