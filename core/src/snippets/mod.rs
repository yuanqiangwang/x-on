//! Snippet library (pure logic): model, storage, v1 migration, full-path search,
//! session restore, import merge and password generator. No Win32 dependency here.

pub mod crypto;
pub mod generator;
pub mod import;
pub mod migrate;
pub mod model;
pub mod search;
pub mod session;
pub mod storage;

pub use crypto::PlainSecret;
pub use model::{
    is_allowed_address, join_list, new_uid, split_list, validate_key, NodeKind, PasswordPolicy,
    PasteMode, SNIPPETS_FILE, SNIPPET_FILE_VERSION, V1_BACKUP_FILE,
};
pub use search::{
    browse_level, breadcrumb, search_nodes, SnippetFilter, SnippetHit, SnippetIndex,
};
pub use session::{resolve_restore, RestorePlan, RestoreState, RESTORE_TTL_MS};
pub use storage::{
    reload_library, Book, JsonSnippetStorage, LoadReport, ReloadOutcome, SecretSealer,
    SnippetStorage, StoredDoc,
};
