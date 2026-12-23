//! The flows feature's model for the app: what the app keeps of each flow
//! on this computer ([`keep`]), the rules of a flow's tab ([`editor`]), the
//! Flows pane ([`list_vm`]) and its cards ([`card_vm`]), a new flow's start
//! ([`new_flow`]) and the files a person imports and exports ([`files`]). No
//! GPUI.

pub mod card_vm;
pub mod editor;
pub mod files;
pub mod keep;
pub mod list_vm;
pub mod new_flow;
