//! The flows feature's model for the app: what the app keeps of each flow
//! on this computer ([`keep`]), the rules of a flow's tab ([`editor`]), the
//! Flows pane ([`list_vm`]) and a new flow's start ([`new_flow`]). No GPUI.

pub mod editor;
pub mod keep;
pub mod list_vm;
pub mod new_flow;
