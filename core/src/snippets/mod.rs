//! Snippet library (pure logic): model, DPAPI-agnostic storage, pinyin/ID
//! search, password generator, and import parsing. No Win32 dependency here.

pub mod crypto;
pub mod generator;
pub mod import;
pub mod model;
pub mod search;
pub mod storage;

pub use crypto::PlainSecret;
pub use model::{
    is_allowed_address, join_list, new_snippet_id, split_list, PasswordPolicy, Snippet, SnippetKind,
    SNIPPETS_FILE,
};
pub use search::{recent_snippets, search_snippets, SnippetFilter, SnippetHit};
pub use storage::{
    Book, JsonSnippetStorage, LoadReport, SecretSealer, SnippetStorage, StoredDoc,
};
