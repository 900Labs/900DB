use db900db_connectors::{DbValue, Envelope, Row};

/// Rebuild the adapter envelope from the desktop reply, without copying cells.
pub fn estimated_bytes(rows: Vec<Vec<DbValue>>) -> usize {
    Envelope {
        rows: rows.into_iter().map(|values| Row { values }).collect(),
    }
    .estimated_encoded_bytes()
}
