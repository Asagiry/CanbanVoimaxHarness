//! Native board presentation. The shell owns the active project, command
//! execution and event subscriptions; this module never writes task/config files.

mod state;
mod view;

pub use view::{BoardIntent, BoardView};
