use openidea_plugin::{Context, Error, Event, Invocation, NotificationLevel, Plugin, host, register_plugin};

mod core;
mod status;
pub mod environments;
mod mcp;

#[derive(Default)]
pub struct EastExpress {
    core: core::Connector,
    synced_metadata: std::collections::HashMap<String, serde_json::Value>,
    status: status::StatusBridge,
}

impl Plugin for EastExpress {
    fn activate(&mut self, _: &Context) -> Result<(), Error> {
        host::subscribe(openidea_plugin::EventKind::SettingsChanged)?;
        for kind in ["file-saved", "files-changed"] {
            host::subscribe_paths(kind, &[environments::CONFIG_PATH])?;
        }
        Ok(())
    }

    fn handle_events(&mut self, events: &[Event], ctx: &Invocation) {
        if events.iter().any(|event| matches!(event,Event::Other{kind,..} if kind=="settings-changed")) {
            self.core.invalidate();
        }
        environments::refresh_on_changes(events, ctx);
    }

    fn run_command(&mut self, id: &str, ctx: &Invocation, arg: Option<&str>) -> Result<Option<String>, Error> {
        match id {
            "contour-connection" => {
                let message = environments::card::connection(self, ctx, arg)?;
                host::notify(NotificationLevel::Info, "Подключение контура", &message);
                Ok(None)
            }
            "check-tasks-mcp" => {
                self.core.call("tasks_check", serde_json::json!({}))?;
                Ok(Some("Соединение установлено. MCP-сервер принял запрос инициализации с сохранённым токеном.".into()))
            }
            "about" => {
                host::notify(
                    NotificationLevel::Info,
                    "Восточный экспресс",
                    concat!("Версия ", env!("CARGO_PKG_VERSION")),
                );
                Ok(None)
            }
            _ => Err(format!("Неизвестная команда: {id}").into()),
        }
    }
}

register_plugin!(EastExpress, views, mcp);

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    #[test]
    fn about_shows_version_without_an_open_editor() {
        let host = MockHost::install();
        EastExpress::default().run_command("about", &host.invocation(), None).unwrap();
        let notifications = host.notifications();
        assert_eq!(notifications.len(), 1);
        assert_eq!(notifications[0].title, "Восточный экспресс");
        assert_eq!(notifications[0].body, concat!("Версия ", env!("CARGO_PKG_VERSION")));
    }
}
