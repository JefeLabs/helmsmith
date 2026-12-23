//! The artifacts the daemon makes itself: a decision, and a day's spending.
//! Their callers come with later work: whoever records a decision, and
//! whoever counts an owner's day of spending.

use chrono::NaiveDate;
use helmsmith_protocol::artifacts::{
    clean_title, is_est_usd, Artifact, ArtifactKind, ArtifactSource, MadeBy, SpendingReport,
    DECISION_MAX_CHARS,
};

use crate::{ArtifactHeader, ArtifactsError, ArtifactsService, Committed, Owner, SourceKey};

/// The longest decision title, in characters, its ellipsis included.
const DECISION_TITLE_CHARS: usize = 120;

/// What a cut title ends with.
const ELLIPSIS: char = '…';

/// A decision's title: its first line, cleaned, cut at 120 characters with
/// an ellipsis; "Decision" when that leaves nothing.
fn decision_title(text: &str) -> String {
    let line = clean_title(text);
    if line.is_empty() {
        return "Decision".to_owned();
    }
    if line.chars().count() <= DECISION_TITLE_CHARS {
        return line;
    }
    let mut cut: String = line.chars().take(DECISION_TITLE_CHARS - 1).collect();
    cut.push(ELLIPSIS);
    cut
}

impl ArtifactsService {
    /// Keeps a decision: one `decision.md` holding `text` and a newline,
    /// titled by its first line. It has no key, so each is kept.
    ///
    /// # Errors
    ///
    /// [`ArtifactsError::Invalid`] for a text that is empty or longer than
    /// 4000 characters once trimmed; any error of [`ArtifactsService::commit`].
    pub async fn add_decision(
        &self,
        owner: Owner,
        made_by: MadeBy,
        text: &str,
    ) -> Result<Artifact, ArtifactsError> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > DECISION_MAX_CHARS {
            return Err(ArtifactsError::Invalid(
                "A decision is 1 to 4000 characters.".to_owned(),
            ));
        }
        let header = ArtifactHeader::new(
            ArtifactKind::Decision,
            ArtifactSource::Daemon,
            &decision_title(text),
            None,
            None,
            owner,
            made_by,
            None,
        )?;
        let mut staging = self.staging().await?;
        let file = format!("{text}\n");
        staging
            .add_file("decision.md", file.as_bytes())
            .await
            .map_err(|why| ArtifactsError::BadManifest(why.sentence().to_owned()))?;
        match self.commit(staging, header).await? {
            Committed::Added(artifact) => Ok(artifact),
            // A decision has no key, so none is ever unchanged.
            Committed::Unchanged(_) => Err(ArtifactsError::Io("keep a decision")),
        }
    }

    /// Keeps `owner`'s spending on `day`: one `spending.json` holding the
    /// report, which is also its body. A day with no runs makes none, and
    /// the same report again is unchanged: both answer `None`. A report that
    /// differs supersedes the day's earlier one.
    ///
    /// # Errors
    ///
    /// Any error of [`ArtifactsService::commit`].
    pub async fn add_spending(
        &self,
        owner: Owner,
        day: NaiveDate,
        report: SpendingReport,
    ) -> Result<Option<Artifact>, ArtifactsError> {
        if report.usage.runs == 0 {
            return Ok(None);
        }
        let estimates = std::iter::once(&report.est_usd)
            .chain(report.by_agent.iter().map(|agent| &agent.est_usd));
        if estimates.flatten().any(|est| !is_est_usd(est)) {
            return Err(ArtifactsError::Invalid(
                "A spending report's estimates are dollars with two decimals.".to_owned(),
            ));
        }
        let day = day.format("%Y-%m-%d").to_string();
        let header = ArtifactHeader::new(
            ArtifactKind::Spending,
            ArtifactSource::Daemon,
            &format!("Spending on {day}"),
            None,
            None,
            owner,
            MadeBy {
                agent: None,
                role: None,
            },
            Some(SourceKey::Daemon(format!("spending-{day}"))),
        )?;
        let file = serde_json::to_vec_pretty(&report)
            .map_err(|_| ArtifactsError::Io("write a spending report"))?;
        let mut staging = self.staging().await?;
        staging
            .add_file("spending.json", file.as_slice())
            .await
            .map_err(|why| ArtifactsError::BadManifest(why.sentence().to_owned()))?;
        match self.commit(staging, header).await? {
            Committed::Added(artifact) => Ok(Some(artifact)),
            Committed::Unchanged(_) => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests;
