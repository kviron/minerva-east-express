use openidea_plugin::{
    Error, Invocation,
    views::{Body, Button, View},
};
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) const EDITOR: &str = "release-card";

#[derive(Deserialize)]
struct Card {
    title: String,
    id: String,
    release: Option<String>,
    build: Option<String>,
    revision: Option<i64>,
    #[serde(default)]
    contours: Vec<CardContour>,
}

#[derive(Deserialize)]
struct CardContour {
    id: Option<String>,
    name: String,
    database_connection_id: Option<String>,
}

fn row(key: &str, label: &str, icon: Option<&str>, detail: Option<&str>) -> Value {
    json!({ "key": key, "label": label, "icon": icon, "detail": detail })
}

fn read(ctx: &Invocation) -> Result<Card, Error> {
    let editor = ctx.editor().ok_or_else(|| Error::Invalid("Откройте карточку релиза".into()))?;
    serde_json::from_str(&editor.document()?.text)
        .map_err(|e| Error::Invalid(format!("Не удалось прочитать карточку релиза: {e}")))
}

impl CardContour {
    fn key(&self) -> &str {
        self.id.as_deref().or(self.database_connection_id.as_deref()).unwrap_or(&self.name)
    }
}

impl Card {
    fn contour_key(&self, contour: &CardContour) -> String {
        format!("contour:{}", json!([self.id, contour.key()]))
    }

    fn page(&self) -> Value {
        let version = self.release.as_deref().or_else(|| self.title.strip_prefix("Релиз "));
        let build = self.build.as_deref().map(build_version);
        let revision = self.revision.map(|n| n.to_string());
        let metadata = [
            ("release", "Релиз", "tag", version),
            ("build", "Бинарники", "file-binary", build.as_deref()),
            ("revision", "Ревизия SVN", "branch", revision.as_deref()),
        ]
        .map(|(key, label, icon, value)| {
            row(key, label, Some(icon), Some(value.filter(|v| !v.is_empty()).unwrap_or("—")))
        });
        let sections: Vec<_> = self
            .contours
            .iter()
            .map(|contour| {
                json!({"id":self.contour_key(contour), "label":contour.name,
                "picker":false, "items":[], "details":[]})
            })
            .collect();
        json!({"title":self.title, "metadata":metadata, "sections":sections,
            "emptyState":sections.is_empty().then(|| json!({"message":"В окружении пока нет контуров.",
                "action":{"icon":"plus","label":"Добавить контур","command":"sync-environment"}}))})
    }
}

pub(super) fn environment_id(ctx: &Invocation) -> Result<String, Error> {
    Ok(read(ctx)?.id)
}

fn operation_label(kind: &str) -> &str {
    match kind {
        "svn.update" => "Обновление SVN",
        "svn.merge" => "Слияние SVN",
        "database.update" | "database.packages" => "Обновление базы",
        "database.patch" => "Применение патча",
        "binaries.update" => "Обновление бинарников",
        other => other,
    }
}

fn phase_label(phase: &str) -> &str {
    match phase {
        "Preparing" => "Подготовка",
        "Applying" => "Применение",
        "Generating" => "Создание скрипта",
        "Updating" | "Update" => "Обновление",
        "Merging" | "Merge" => "Слияние",
        "Reconciling" => "Проверка результата",
        "Executing" => "Выполнение",
        "Completed" => "Завершено",
        other => other,
    }
}
fn operation_summary(op: &Value) -> String {
    let name = operation_label(op["kind"].as_str().unwrap_or("Операция"));
    let phase = phase_label(op["phase"].as_str().unwrap_or(""));
    let detail = match op["state"].as_str() {
        Some("Failed") => format!("Ошибка · {phase}"),
        Some("NeedsAttention") => format!("Требуется проверка · {phase}"),
        _ => phase.to_owned(),
    };
    if detail.is_empty() { name.into() } else { format!("{name} · {detail}") }
}
// Receipts and channel pointers identify builds by dated folder names.
fn build_version(build: &str) -> String {
    if let Some((_, suffix)) = build.rsplit_once(")_") {
        let parts: Vec<_> = suffix.split('_').collect();
        if parts.len() == 4 && parts.iter().all(|n| n.parse::<u32>().is_ok()) {
            return parts.join(".");
        }
    }
    build.to_owned()
}

fn svn_update(status: &crate::status::Status) -> Option<&Value> {
    let item = status.resource_for("svn", "")?;
    let d = &item["details"];
    if !status.ready()
        || status.error().is_some()
        || status.operations().next().is_some()
        || item["state"] != "ready"
        || item["checkedAt"].as_i64().is_none()
        || d["metadataRevision"].as_i64().is_none()
        || d["conflicts"].as_u64() != Some(0)
    {
        return None;
    }
    (d["incoming"].as_u64().unwrap_or(0) > 0 || d["incomingCommits"].as_u64().unwrap_or(0) > 0).then_some(item)
}

fn project_status(page: &mut Value, status: Option<&crate::status::Status>) {
    page["live"] = json!(true);
    let Some(status) = status else {
        page["activity"] = json!("Получаем состояние окружения…");
        return;
    };
    if let Some(op) = status.operations().next() {
        page["activity"] = json!(operation_summary(op));
    }
    if let Some(message) = status.error() {
        page["notice"] = json!(message);
    } else if let Some(issue) = status.issues().first() {
        page["notice"] = json!(operation_summary(issue));
    }

    if let Some(binaries) = status.resource_for("binaries", "").filter(|v| v["state"] == "ready") {
        let d = &binaries["details"];
        if let Some(build) = d["installed"].as_str() {
            page["metadata"][1]["detail"] = json!(build_version(build));
        }
        if d["comparison"] == "available"
            && let Some(build) = d["recommended"].as_str()
        {
            page["metadataActions"]["build"] = json!({"icon":"arrow-up",
                "label":format!("Доступна сборка {}", build_version(build))});
        }
    }
    if let Some(svn) = status.resource_for("svn", "").filter(|v| v["state"] == "ready")
        && let Some(revision) = svn["details"]["revision"].as_u64()
    {
        page["metadata"][2]["detail"] = json!(revision.to_string());
    }
    if let Some(item) = svn_update(status) {
        let count = item["details"]["incomingCommits"].as_u64();
        let label = match count {
            Some(n) => format!("Обновить пакеты SVN · входящих коммитов: {n}"),
            None => "Обновить пакеты SVN · число входящих коммитов неизвестно".into(),
        };
        page["metadataActions"]["revision"] =
            json!({"icon":"refresh","label":label,"count":count,"command":"update-svn"});
    }
}

pub(super) fn update_packages(plugin: &mut crate::EastExpress, ctx: &Invocation) -> Result<(), Error> {
    let env = environment_id(ctx)?;
    let observed = plugin
        .status
        .status(&env)
        .and_then(svn_update)
        .ok_or_else(|| Error::Invalid("Статус пакетов изменился. Дождитесь следующей проверки.".into()))?;
    let revision = observed["details"]["metadataRevision"].as_i64().unwrap();
    // Two windows (or a retry after a lost response) submit the same intent for this observation.
    let key = json!([
        "minerva.east-express/update-svn",
        env,
        revision,
        observed["checkedAt"],
        observed["details"]["repositoryRevision"]
    ]);
    let id = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, key.to_string().as_bytes()).to_string();
    if !plugin.core.environments(ctx)?.iter().any(|e| e.id == env && e.present) {
        return Err(Error::Invalid("Окружение недоступно в этой рабочей папке.".into()));
    }
    let receipt = plugin.core.call(
        "svn_update_start",
        json!({"operationId":id,"request":{
        "environment_id":env,"expected_metadata_revision":revision,"path":"","revision":null}}),
    )?;
    if receipt["operationId"] != id || receipt["environmentId"] != env {
        return Err(Error::Invalid("Ядро вернуло квитанцию другой операции.".into()));
    }
    plugin.status.submitted(&env, receipt);
    Ok(())
}
pub(super) fn render(
    ctx: &Invocation,
    bridge: &crate::status::StatusBridge,
    metadata: Option<&Value>,
) -> Result<View, Error> {
    let mut card = read(ctx)?;
    if let Some(metadata) = metadata {
        if let Some(contours) = metadata.get("contours") {
            card.contours = serde_json::from_value(contours.clone()).map_err(|e| Error::Invalid(e.to_string()))?;
        }
        card.revision = metadata["svn_revision"].as_i64();
        card.build = metadata["binary_build"].as_str().map(str::to_owned);
    }
    let mut page = card.page();
    project_status(&mut page, bridge.status(&card.id));
    let mut view = View::new(Body::Other { kind: "sections".into(), data: page.to_string() });
    view.toolbar.push(Button::new("sync-environment", "Синхронизировать контуры").icon("refresh"));
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_release_document_renders_unknown_versions_and_no_contours() {
        let card: Card = serde_json::from_value(json!({"id":"env","title":"Релиз 3.6"})).unwrap();
        let page = card.page();
        assert_eq!(page["metadata"][0]["detail"], "3.6");
        assert_eq!(page["metadata"][1]["detail"], "—");
        assert_eq!(page["sections"], json!([]));
        assert_eq!(page["emptyState"]["action"]["label"], "Добавить контур");
    }

    #[test]
    fn each_contour_is_an_empty_tab_with_a_stable_entity_key() {
        let card: Card = serde_json::from_value(json!({"id":"env:a","title":"A","revision":123,
            "contours":[{"id":"db:1","name":"Основной"},{"id":"db:2","name":"Тестовый"}]}))
        .unwrap();
        let page = card.page();
        assert_eq!(page["metadata"][2]["detail"], "123");
        let tabs = page["sections"].as_array().unwrap();
        assert_eq!(tabs.len(), 2);
        for (tab, contour) in tabs.iter().zip(&card.contours) {
            assert_eq!(tab["id"], card.contour_key(contour));
            assert_eq!(tab["label"], contour.name);
            assert_eq!(tab["items"], json!([]));
            assert_eq!(tab["details"], json!([]));
        }
        assert_eq!(build_version("2026_12_01(11_22)_3_6_50_7515"), "3.6.50.7515");
    }
}

pub(crate) fn connection(
    plugin: &mut crate::EastExpress,
    ctx: &Invocation,
    key: Option<&str>,
) -> Result<String, Error> {
    let (environment_id, contour_id): (String, String) = key
        .and_then(|k| k.strip_prefix("contour:"))
        .and_then(|s| serde_json::from_str(s).ok())
        .ok_or_else(|| Error::Invalid("Выберите контур в карточке релиза".into()))?;
    let environment = plugin
        .core
        .environments(ctx)?
        .into_iter()
        .find(|e| e.id == environment_id)
        .ok_or_else(|| Error::NotFound(environment_id))?;
    for value in environment.metadata.contours {
        let c: CardContour = serde_json::from_value(value).map_err(|e| Error::Invalid(e.to_string()))?;
        if c.key() == contour_id {
            return Ok(format!(
                "{} · {}",
                c.name,
                c.database_connection_id.as_deref().unwrap_or("Подключение не указано")
            ));
        }
    }
    Err(Error::NotFound(contour_id))
}

pub(super) fn synchronize(plugin: &mut crate::EastExpress, ctx: &Invocation) -> Result<(), Error> {
    let id = environment_id(ctx)?;
    if !plugin.core.environments(ctx)?.iter().any(|e| e.id == id && e.present) {
        return Err(Error::Invalid("Окружение недоступно в рабочей папке".into()));
    }
    let preview = plugin.core.call("environment_sync_preview", json!({"environment_id":id}))?;
    let mut lines = vec!["Контуры из rdboadm.ini:".to_owned()];
    for c in preview["contours"].as_array().into_iter().flatten() {
        let change = match c["change"].as_str().unwrap_or("") {
            "added" | "add" | "new" => "добавить",
            "updated" | "update" => "обновить",
            "unchanged" => "без изменений",
            "missing" | "retained" => "сохранить",
            _ => "синхронизировать",
        };
        lines.push(format!(
            "• {} ({}) — {} · {}:{}/{}",
            c["name"].as_str().unwrap_or("—"),
            c["native_profile"].as_str().unwrap_or("—"),
            change,
            c["host"].as_str().unwrap_or("—"),
            c["port"],
            c["database"].as_str().unwrap_or("—")
        ));
    }
    if preview["contours"].as_array().is_none_or(|v| v.is_empty()) {
        lines.push("Профили не найдены.".into());
    }
    lines.push("\nВерсии бинарников:".into());
    for binary in preview["binaries"].as_array().into_iter().flatten() {
        lines.push(format!(
            "• {}: {}",
            binary["path"].as_str().unwrap_or("—"),
            binary["file_version"].as_str().unwrap_or("—")
        ));
    }
    if preview["binaries"].as_array().is_none_or(|v| v.is_empty()) { lines.push("Файлы клиента не найдены.".into()); }
    lines.push("\nРабочие копии SVN:".into());
    for wc in preview["working_copies"].as_array().into_iter().flatten() {
        lines.push(format!(
            "• {}: {} · r{}",
            wc["path"].as_str().unwrap_or("—"),
            wc["url"].as_str().unwrap_or("—"),
            wc["revision"]
        ));
    }
    if preview["working_copies"].as_array().is_none_or(|v| v.is_empty()) {
        lines.push("Рабочие копии не найдены.".into());
    }
    for w in preview["warnings"].as_array().into_iter().flatten() {
        if let Some(w) = w.as_str() {
            lines.push(format!("\n{w}"));
        }
    }
    lines.push("\nПрименить изменения? Существующие доступы и исчезнувшие профили сохранятся.".into());
    if !openidea_plugin::host::confirm("Синхронизация контуров", &lines.join("\n"))? {
        return Ok(());
    }
    plugin.core.call(
        "environment_sync_apply",
        json!({"environment_id":id,
        "expected_metadata_revision":preview["expected_metadata_revision"], "preview_hash":preview["preview_hash"]}),
    )?;
    if let Some(environment) = plugin.core.environments(ctx)?.into_iter().find(|e| e.id == id) {
        plugin.synced_metadata.insert(
            id,
            json!({"contours":environment.metadata.contours,
            "svn_revision":environment.metadata.svn_revision,"binary_build":environment.metadata.binary_build}),
        );
    }
    openidea_plugin::host::refresh_view("environments");
    openidea_plugin::host::refresh_view(EDITOR);
    Ok(())
}
