use crate::app::{AppError, Db900App, MutationOutcome};

impl Db900App {
    /// Exercise both native commands in the same order as the Query editor.
    pub fn review_and_execute(
        &self,
        session_id: &str,
        sql: &str,
        confirmed_sql: &str,
        typed_word: Option<&str>,
    ) -> Result<MutationOutcome, AppError> {
        let review = self.review_statement(session_id, sql)?;
        self.execute_mutation(
            session_id,
            sql,
            confirmed_sql,
            typed_word,
            review.review_id.as_deref().unwrap_or_default(),
        )
    }
}
