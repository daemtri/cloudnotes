//! Huawei Cloud notes API client and note content model.

pub mod client;
pub mod content;
pub mod error;
pub mod login;
pub mod model;
pub mod session;

pub use client::CloudNotesClient;
pub use error::NotesError;
pub use login::{ConfirmedLogin, LoginStart, QrLoginFlow, QrPoll};
pub use model::{
    CategoryFilter, NoteDetail, NoteDetailInfo, NoteListItem, NoteListPage, NoteSummary, NoteView,
    Tag, TagCatalog, format_time,
};
pub use session::Session;
