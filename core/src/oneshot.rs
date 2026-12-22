use std::borrow::Cow;
use std::path::PathBuf;

use eukhe_client::daemon_client::DaemonClient;
use eukhe_types::daemon::{DaemonCommand, DaemonSessionLifecycle, PromptInput};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::daemon::no_rest;

const WRITER_PROMPT: &str = "You write short text from what the user gives you: commit messages, pull request titles and descriptions, thread titles. Everything you need is in the message. Use no tools and read no files. Reply with only the text asked for, in the form asked for.";

#[derive(Clone)]
pub(crate) struct TextGen {
    client: watch::Receiver<Option<DaemonClient>>,
    session_dir: Option<PathBuf>,
    home: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Config<'a> {
    cwd: &'a str,
    system_prompt: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_dir: Option<Cow<'a, str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Created<'a> {
    #[serde(borrow)]
    active_session_id: Cow<'a, str>,
}

#[derive(Deserialize)]
struct Answer<'a> {
    #[serde(borrow)]
    text: Cow<'a, str>,
}

impl TextGen {
    pub(crate) fn new(
        client: watch::Receiver<Option<DaemonClient>>,
        session_dir: Option<PathBuf>,
        home: String,
    ) -> Self {
        Self { client, session_dir, home }
    }

    pub(crate) async fn one_shot(
        &self,
        prompt: String,
        provider: Option<&str>,
        model: Option<&str>,
    ) -> Result<String, String> {
        let client = self.client.borrow().clone().ok_or_else(|| "Not connected to the Eukhe daemon.".to_owned())?;
        let (provider, model) = provider.zip(model).unzip();
        let config = Config {
            cwd: &self.home,
            system_prompt: WRITER_PROMPT,
            session_dir: self.session_dir.as_deref().map(|dir| dir.to_string_lossy()),
            provider,
            model,
        };
        let config = serde_json::to_value(config).map_err(|error| error.to_string())?;
        let created = client
            .request_ok(DaemonCommand::Create {
                id: None,
                session_path: None,
                continue_recent: None,
                no_session: Some(true),
                name: None,
                config: Some(config),
                runtime_metadata: None,
                lifecycle: Some(DaemonSessionLifecycle::ClientOwned),
                env: None,
                launch_env: None,
                rest: no_rest(),
            })
            .await
            .map_err(|error| format!("{error:#}"))?;
        let active = Created::deserialize(&created)
            .map_err(|_error| "The daemon opened a session without an id.".to_owned())?
            .active_session_id
            .into_owned();
        let answer = ask(&client, &active, prompt).await;
        let killed =
            client.request_ok(DaemonCommand::Kill { id: None, active_session_id: active, rest: no_rest() }).await;
        let answer = answer?;
        killed.map_err(|error| format!("{error:#}"))?;
        Ok(answer)
    }
}

async fn ask(client: &DaemonClient, active: &str, prompt: String) -> Result<String, String> {
    client
        .request_ok(DaemonCommand::PromptAndWait {
            id: None,
            active_session_id: active.to_owned(),
            message: prompt,
            input: PromptInput {
                content: None,
                images: None,
                streaming_behavior: None,
                queue_if_busy: None,
                expand_prompt_templates: None,
                source: None,
                agent_message_id: None,
                custom_message: None,
                queue_key: None,
                prefix_messages: None,
                admission_id: None,
                rlm_notice_nonce: None,
                reply_to: None,
            },
            rest: no_rest(),
        })
        .await
        .map_err(|error| format!("{error:#}"))?;
    let data = client
        .request_ok(DaemonCommand::GetLastAssistantText {
            id: None,
            active_session_id: active.to_owned(),
            rest: no_rest(),
        })
        .await
        .map_err(|error| format!("{error:#}"))?;
    Answer::deserialize(&data)
        .ok()
        .map(|answer| answer.text.into_owned())
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| "The model returned no text.".to_owned())
}
