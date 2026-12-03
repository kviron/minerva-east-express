//! Presentation DTOs and views; project and process operations belong to oe-core.
mod model;
pub(crate) mod card;
mod view;
pub const CONFIG_PATH: &str = ".conf/east-express.toml";
pub use model::{Contour, ContourRole, CoreEnvironment, Database, Environment, Process, Registry, Release, SvnSource};
pub(crate) use view::refresh_on_changes;
