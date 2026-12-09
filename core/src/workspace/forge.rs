use std::borrow::Cow;
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;

use super::diff;
use super::git::{GhPull, PR_FIELDS};
use super::model::{PrCheck, PrComment, PrEvent, PullRequestDetail};
use super::process::run_ok;
use super::time::parse_rfc3339_ms;

const SLOW: Duration = Duration::from_secs(60);
const DETAIL_FIELDS: &str = "body,author,createdAt,comments,reviews,commits,mergedAt,mergedBy,closedAt";
const EVENT_TEXT_CHARS: usize = 280;

pub(crate) async fn pull_request_detail(project: &Path, number: u64) -> Result<PullRequestDetail, String> {
    let number = number.to_string();
    let fields = format!("{PR_FIELDS},{DETAIL_FIELDS}");
    let view = run_ok("gh", ["pr", "view", number.as_str(), "--json", fields.as_str()], project, SLOW).await?;
    let patch = run_ok("gh", ["pr", "diff", number.as_str(), "--color", "never"], project, SLOW).await?;
    let endpoint = format!("repos/{{owner}}/{{repo}}/pulls/{number}/comments?per_page=100");
    let review = run_ok("gh", ["api", endpoint.as_str()], project, SLOW).await.unwrap_or_else(|_| "[]".to_string());
    parse_detail(&view, &patch, &review)
}

#[derive(Deserialize)]
struct Actor<'a> {
    #[serde(borrow)]
    login: Option<Cow<'a, str>>,
    #[serde(borrow)]
    name: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Comment<'a> {
    #[serde(borrow)]
    author: Option<Actor<'a>>,
    #[serde(borrow)]
    body: Option<Cow<'a, str>>,
    #[serde(borrow)]
    created_at: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit<'a> {
    #[serde(borrow, default)]
    authors: Vec<Actor<'a>>,
    #[serde(borrow)]
    committed_date: Option<Cow<'a, str>>,
    #[serde(borrow)]
    message_headline: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Review<'a> {
    #[serde(borrow)]
    author: Option<Actor<'a>>,
    #[serde(borrow)]
    state: Option<Cow<'a, str>>,
    #[serde(borrow)]
    body: Option<Cow<'a, str>>,
    #[serde(borrow)]
    submitted_at: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
enum CheckKind {
    StatusContext,
    #[serde(other)]
    CheckRun,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check<'a> {
    #[serde(rename = "__typename")]
    kind: Option<CheckKind>,
    #[serde(borrow)]
    context: Option<Cow<'a, str>>,
    #[serde(borrow)]
    state: Option<Cow<'a, str>>,
    #[serde(borrow)]
    target_url: Option<Cow<'a, str>>,
    #[serde(borrow)]
    name: Option<Cow<'a, str>>,
    #[serde(borrow)]
    conclusion: Option<Cow<'a, str>>,
    #[serde(borrow)]
    status: Option<Cow<'a, str>>,
    #[serde(borrow)]
    details_url: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Detail<'a> {
    #[serde(borrow)]
    body: Option<Cow<'a, str>>,
    #[serde(borrow)]
    author: Option<Actor<'a>>,
    #[serde(borrow)]
    created_at: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    comments: Vec<Comment<'a>>,
    #[serde(borrow, default)]
    reviews: Vec<Review<'a>>,
    #[serde(borrow, default)]
    commits: Vec<Commit<'a>>,
    #[serde(borrow)]
    merged_at: Option<Cow<'a, str>>,
    #[serde(borrow)]
    merged_by: Option<Actor<'a>>,
    #[serde(borrow)]
    closed_at: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    status_check_rollup: Vec<Check<'a>>,
}

#[derive(Deserialize)]
struct ReviewComment<'a> {
    #[serde(borrow)]
    user: Option<Actor<'a>>,
    #[serde(borrow)]
    body: Option<Cow<'a, str>>,
    #[serde(borrow)]
    created_at: Option<Cow<'a, str>>,
    #[serde(borrow)]
    path: Option<Cow<'a, str>>,
    line: Option<u64>,
    original_line: Option<u64>,
}

fn text(value: Option<&Cow<'_, str>>) -> String {
    value.map_or_else(String::new, ToString::to_string)
}

fn login(actor: Option<&Actor<'_>>) -> Option<String> {
    actor.and_then(|actor| actor.login.as_deref()).map(str::to_string)
}

fn time(value: Option<&Cow<'_, str>>) -> Option<i64> {
    value.and_then(|text| parse_rfc3339_ms(text))
}

#[expect(clippy::disallowed_methods, reason = "a GitHub state word folded for display")]
fn lower(value: Option<&Cow<'_, str>>) -> String {
    value.map(|text| text.to_lowercase()).unwrap_or_default()
}

fn summary(body: &str) -> String {
    let line = body.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    if line.chars().count() <= EVENT_TEXT_CHARS {
        return line.to_string();
    }
    let mut cut: String = line.chars().take(EVENT_TEXT_CHARS).collect();
    cut.push('…');
    cut
}

fn check(value: &Check<'_>) -> PrCheck {
    let (name, state, url) = match value.kind {
        Some(CheckKind::StatusContext) => {
            (text(value.context.as_ref()), lower(value.state.as_ref()), &value.target_url)
        }
        Some(CheckKind::CheckRun) | None => {
            let conclusion = lower(value.conclusion.as_ref());
            let state = if conclusion.is_empty() { lower(value.status.as_ref()) } else { conclusion };
            (text(value.name.as_ref()), state, &value.details_url)
        }
    };
    PrCheck { name, state, url: url.as_deref().filter(|url| !url.is_empty()).map(str::to_string) }
}

pub(crate) fn parse_detail(view: &str, patch: &str, review_comments: &str) -> Result<PullRequestDetail, String> {
    let detail: Detail<'_> = serde_json::from_str(view).map_err(|error| format!("unexpected gh output: {error}"))?;
    let pull =
        serde_json::from_str::<GhPull>(view).map_err(|error| format!("unexpected gh output: {error}"))?.into_pull();
    let author = login(detail.author.as_ref());
    let created_at = time(detail.created_at.as_ref());
    let review: Vec<ReviewComment<'_>> = serde_json::from_str(review_comments).unwrap_or_default();
    let mut comments: Vec<PrComment> = Vec::with_capacity(detail.comments.len() + review.len());
    comments.extend(detail.comments.iter().map(|comment| PrComment {
        author: login(comment.author.as_ref()).unwrap_or_default(),
        body: text(comment.body.as_ref()),
        created_at: time(comment.created_at.as_ref()),
        path: None,
        line: None,
    }));
    comments.extend(review.iter().map(|comment| PrComment {
        author: login(comment.user.as_ref()).unwrap_or_default(),
        body: text(comment.body.as_ref()),
        created_at: time(comment.created_at.as_ref()),
        path: comment.path.as_deref().map(str::to_string),
        line: comment.line.or(comment.original_line).and_then(|line| u32::try_from(line).ok()),
    }));
    comments.sort_by_key(|comment| comment.created_at.unwrap_or(i64::MAX));
    let mut timeline = Vec::with_capacity(2 + detail.commits.len() + detail.comments.len() + detail.reviews.len());
    timeline.push(PrEvent { kind: "opened".to_string(), actor: author.clone(), created_at, text: pull.title.clone() });
    for commit in &detail.commits {
        let actor = commit
            .authors
            .first()
            .and_then(|person| person.login.as_deref().filter(|login| !login.is_empty()).or(person.name.as_deref()))
            .map(str::to_string);
        timeline.push(PrEvent {
            kind: "commit".to_string(),
            actor,
            created_at: time(commit.committed_date.as_ref()),
            text: text(commit.message_headline.as_ref()),
        });
    }
    for comment in &detail.comments {
        timeline.push(PrEvent {
            kind: "comment".to_string(),
            actor: login(comment.author.as_ref()),
            created_at: time(comment.created_at.as_ref()),
            text: summary(comment.body.as_deref().unwrap_or_default()),
        });
    }
    for review in &detail.reviews {
        let state = lower(review.state.as_ref());
        let body = summary(review.body.as_deref().unwrap_or_default());
        timeline.push(PrEvent {
            kind: "review".to_string(),
            actor: login(review.author.as_ref()),
            created_at: time(review.submitted_at.as_ref()),
            text: if body.is_empty() { state } else { format!("{state}: {body}") },
        });
    }
    if let Some(merged_at) = time(detail.merged_at.as_ref()) {
        timeline.push(PrEvent {
            kind: "merged".to_string(),
            actor: login(detail.merged_by.as_ref()),
            created_at: Some(merged_at),
            text: format!("into {}", pull.base),
        });
    } else if let Some(closed_at) = time(detail.closed_at.as_ref()) {
        timeline.push(PrEvent {
            kind: "closed".to_string(),
            actor: None,
            created_at: Some(closed_at),
            text: String::new(),
        });
    }
    timeline.sort_by_key(|event| event.created_at.unwrap_or(i64::MAX));
    let checks = detail.status_check_rollup.iter().map(check).collect();
    Ok(PullRequestDetail {
        body: text(detail.body.as_ref()),
        author,
        created_at,
        files: diff::parse(patch),
        comments,
        timeline,
        checks,
        pull,
    })
}
