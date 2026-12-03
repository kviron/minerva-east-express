use openidea_plugin::views::{Body, Button, ListItem, View, ViewEvent, Viewport, Views};
use openidea_plugin::{Error, Event, Invocation, host};

use super::CONFIG_PATH;
use crate::EastExpress;

const RUNNING_VIEW_ID: &str = "running-clients";

const VIEW_ID: &str = "environments";

pub(super) fn render_running(result: Result<Vec<super::Process>, Error>) -> View {
    let (body, status) = match result {
        Ok(items) if items.is_empty() => (Body::Message("Процессы Восточного экспресса не найдены.".into()), None),
        Ok(items) => {
            let count = items.len();
            let rows = items
                .into_iter()
                .map(|process| {
                    let window = match process.window {
                        Some(true) => "есть\u{a0}окно".into(),
                        Some(false) => "без\u{a0}окна".into(),
                        None => format!("сеанс\u{a0}{}", process.session),
                    };
                    ListItem::new(&process.pid.to_string(), &format!("{}.exe", process.name))
                        .detail(&format!("PID\u{a0}{} · {window}", process.pid))
                })
                .collect();
            (Body::List(rows), Some(format!("Процессов: {count}")))
        }
        Err(error) => (Body::Message(error.to_string()), None),
    };
    View { toolbar: vec![Button::new("refresh", "Обновить список").icon("refresh")], body, status }
}

impl Views for EastExpress {
    fn render(&mut self, view: &str, _: Option<Viewport>, ctx: &Invocation) -> Result<View, Error> {
        if view == super::card::EDITOR {
            let id = super::card::environment_id(ctx)?;
            return super::card::render(ctx, &self.status, self.synced_metadata.get(&id));
        }
        if view == RUNNING_VIEW_ID {
            return Ok(render_running(self.core.list_processes(ctx)));
        }
        if view != VIEW_ID {
            return Err(Error::NotFound(view.into()));
        }
        let (body, status) = match self.core.environments(ctx) {
            Ok(items) if items.is_empty() => {
                (Body::Message("В ядре пока нет зарегистрированных окружений".into()), None)
            }
            Ok(items) => {
                let count = items.len();
                let rows = items
                    .into_iter()
                    .map(|e| {
                        let count = e.metadata.contours.len();
                        let detail = if !e.present { "Недоступно".to_owned() } else if count == 0 {
                            "Контуры не зарегистрированы".to_owned()
                        } else { format!("Контуры: {count}") };
                        ListItem::new(&e.id, &e.title()).detail(&detail)
                    })
                    .collect();
                (Body::List(rows), Some(format!("Окружений: {count}")))
            }
            Err(error) => (Body::Message(format!("Не удалось загрузить окружения ядра: {error}")), None),
        };
        Ok(View {
            toolbar: vec![Button::new("refresh", "Обновить список").icon("refresh")], body, status
        })
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if view == "release-card" {
            match event {
                ViewEvent::Message(text) => self.status.message(&mut self.core, || super::card::environment_id(ctx), &text)?,
                ViewEvent::Button(id) if id == "sync-environment" => super::card::synchronize(self, ctx)?,
                ViewEvent::Button(id) if id == "update-svn" => super::card::update_packages(self, ctx)?,
                _ => {}
            }
            return Ok(());
        }
        if view == RUNNING_VIEW_ID {
            if matches!(event, ViewEvent::Button(id) if id == "refresh") {
                host::refresh_view(view);
            }
            return Ok(());
        }
        if view != VIEW_ID {
            return Ok(());
        }
        match event {
            ViewEvent::Button(id) if id == "refresh" => host::refresh_view(VIEW_ID),
            ViewEvent::Select(id) | ViewEvent::Activate(id) => {
                let item = self.core.environments(ctx)?.into_iter().find(|e| e.id == id)
                    .ok_or_else(|| Error::NotFound(id.clone()))?;
                use std::hash::{Hash, Hasher};
                let mut key = std::collections::hash_map::DefaultHasher::new();
                (ctx.project().ok_or("Откройте проект")?.root()?, id).hash(&mut key);
                let name: String = item.title().chars().take(64).map(|c| {
                    if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }
                }).collect();
                let path = format!("{}/{}-{:016x}.oe-release", host::fs::plugin_dir()?, name, key.finish());
                let document = serde_json::json!({"title": item.title(), "directory":item.directory,"id":item.id,"release":item.metadata.release_version,"build":item.metadata.binary_build,"revision":item.metadata.svn_revision,"branch":item.metadata.svn_branch_path,"contours":item.metadata.contours,"present":item.present}).to_string();
                host::fs::write_bytes(&path, document.as_bytes())?;
                host::open_editor(&path, None)?;
            }
            _ => {}
        }
        Ok(())
    }
}

pub(crate) fn refresh_on_changes(events: &[Event], ctx: &Invocation) {
    let Some(root) = ctx.project().and_then(|project| project.root().ok()) else { return };
    let root = root.replace('\\', "/");
    let path = format!("{}/{CONFIG_PATH}", root.trim_end_matches('/'));
    let is_config = |candidate: &str| {
        let candidate = candidate.replace('\\', "/");
        candidate == CONFIG_PATH || candidate == path
    };
    if events.iter().any(|event| match event {
        Event::FileSaved(saved) => is_config(saved),
        Event::FilesChanged(batch) => {
            batch.created.iter().chain(&batch.modified).chain(&batch.removed).any(|p| is_config(p))
        }
        _ => false,
    }) {
        host::refresh_view(VIEW_ID);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::{FilesChanged, mock::MockHost};
    #[test]
    fn refreshes_only_the_invoking_projects_config() {
        let mock = MockHost::install().with_capabilities(&["project.read"]);
        let context = mock.invocation();
        let change =
            |path: &str| Event::FilesChanged(FilesChanged { modified: vec![path.into()], ..Default::default() });
        refresh_on_changes(&[change("/other/.conf/east-express.toml")], &context);
        assert!(mock.refreshed_views().is_empty());
        refresh_on_changes(&[change("/project/.conf/east-express.toml")], &context);
        assert_eq!(mock.refreshed_views(), [VIEW_ID]);
    }
}
