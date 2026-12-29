//! The extension surface for crates that own a PostgreSQL schema of their own (for example
//! `cfa4-ai-store`, the `ai` schema). The pool, the error mapping and the input checks stay in
//! this crate; the schema's typed API and its tests live in the owning crate. Migrations stay in
//! [`crate::migrate`] (the list is append-only and shared).

use crate::{Store, StoreError};

/// A pooled connection of `store`.
pub async fn client(store: &Store) -> Result<deadpool_postgres::Object, StoreError> {
    store.client().await
}

/// The error for a failed query, with connection loss mapped to [`StoreError::Unavailable`].
pub fn postgres_error(e: tokio_postgres::Error) -> StoreError {
    StoreError::postgres(e)
}

/// The error for any other failure while building or running a query.
pub fn query_error<E: std::error::Error + 'static>(e: E) -> StoreError {
    StoreError::query(e)
}

/// Check a text field's length (in characters) and that it has no NUL.
pub fn check_text(field: &str, value: &str, min: usize, max: usize) -> Result<(), StoreError> {
    crate::check_text(field, value, min, max)
}

/// Check that a value is 64 lowercase hex characters.
pub fn check_sha256(field: &str, value: &str) -> Result<(), StoreError> {
    crate::check_sha256(field, value)
}

/// Check that a value has the UUID form.
pub fn check_uuid(field: &str, value: &str) -> Result<(), StoreError> {
    crate::check_uuid(field, value)
}

/// Write one enveloped outbox event in the caller's transaction.
pub async fn emit_event(
    tx: &tokio_postgres::Transaction<'_>,
    entity_id: &str,
    subject: &str,
    schema_id: &str,
    payload: &serde_json::Value,
) -> Result<(), StoreError> {
    crate::outbox::emit_with_schema(tx, entity_id, subject, schema_id, payload).await
}
