use minerva_east_express::EastExpress;
use openidea_plugin::{
    HttpResponse, ProcessOutput,
    mock::MockHost,
    views::{Body, ViewEvent, Views},
};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
#[test]
fn sync_requires_confirmation_and_applies_exact_preview_then_refreshes_tabs() {
    let mock = MockHost::install().with_capabilities(&[
        "editor.read",
        "project.read",
        "storage",
        "secrets",
        "net:127.0.0.1",
        "process:powershell",
    ]);
    mock.set_setting("oeCoreExecutable", r#""C:/core.exe""#);
    mock.declare_secret("oe-core-api-token");
    mock.on_process("powershell", |_, _| {
        Ok(ProcessOutput {
            status: Some(0),
            stdout: json!({"endpoint":"http://127.0.0.1:7550/mcp","token":"fixture"}).to_string(),
            stderr: String::new(),
        })
    });
    let calls = Rc::new(RefCell::new(Vec::new()));
    let seen = calls.clone();
    mock.on_fetch(move|r|{
  let msg:Value=serde_json::from_slice(r.body.as_ref().unwrap()).unwrap();
  let result=match msg["method"].as_str().unwrap(){
   "initialize"=>json!({}),
   "notifications/initialized"=>return Ok(HttpResponse{status:202,..Default::default()}),
   "tools/call"=>{
    let name=msg["params"]["name"].as_str().unwrap();seen.borrow_mut().push(name.to_owned());
    let result=match name {
     "core_configure"=>json!({}),
     "environments_list"=>json!([{"id":"env","name":"Env","directory":"/project/env","present":true,"has_client_32":true,"has_client_64":false,"metadata":{"contours":[{"id":"main","name":"Main"}]}}]),
     "environment_sync_preview"=>json!({"environment_id":"env","expected_metadata_revision":7,"preview_hash":"reviewed","contours":[],"working_copies":[],"warnings":[]}),
     "environment_sync_apply"=>{assert_eq!(msg["params"]["arguments"],json!({"environment_id":"env","expected_metadata_revision":7,"preview_hash":"reviewed"}));json!({})},
     _=>panic!("unexpected {name}"),
    };json!({"structuredContent":result})
   },_=>panic!(),
  };
  Ok(HttpResponse{status:200,body:json!({"jsonrpc":"2.0","id":1,"result":result}).to_string().into_bytes(),..Default::default()})
 });
    mock.open_editor("/project/env.oe-release", "json", r#"{"id":"env","title":"Env"}"#, &[]);
    let ctx = mock.invocation();
    let mut plugin = EastExpress::default();
    plugin.handle("release-card", ViewEvent::Button("sync-environment".into()), &ctx).unwrap();
    assert!(!calls.borrow().iter().any(|c| c == "environment_sync_apply"));
    mock.answer_next_prompt(Some(&[]));
    plugin.handle("release-card", ViewEvent::Button("sync-environment".into()), &ctx).unwrap();
    assert_eq!(calls.borrow().iter().filter(|c| *c == "environment_sync_apply").count(), 1);
    let view = plugin.render("release-card", None, &ctx).unwrap();
    assert_eq!(view.toolbar.len(), 1);
    let Body::Other { data, .. } = view.body else { panic!() };
    let page: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(page["sections"][0]["label"], "Main");
    assert!(mock.refreshed_views().contains(&"environments".to_owned()));
}
