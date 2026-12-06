//! The browser side of passkey ceremonies (navigator.credentials).

use webauthn_rs_proto::{
    CreationChallengeResponse, PublicKeyCredential, RegisterPublicKeyCredential,
    RequestChallengeResponse,
};

/// Why the browser's passkey prompt did not produce a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptError {
    /// The member cancelled, the prompt timed out, or the browser refused.
    Cancelled,
    /// This browser has no passkey support.
    Unsupported,
    /// The device already holds one of this member's passkeys (excluded credential).
    AlreadyRegistered,
    Failed(String),
}

impl PromptError {
    /// The error for a `DOMException` the prompt rejected with, by its name.
    pub fn from_dom_error(name: &str, message: String) -> Self {
        match name {
            "NotAllowedError" | "AbortError" => Self::Cancelled,
            "NotSupportedError" => Self::Unsupported,
            "InvalidStateError" => Self::AlreadyRegistered,
            _ => Self::Failed(message),
        }
    }

    pub fn message(&self, what: &str) -> String {
        match self {
            Self::Cancelled => {
                format!("The passkey prompt was cancelled or timed out. {what} You can try again.")
            }
            Self::Unsupported => "This browser does not support passkeys.".to_string(),
            Self::AlreadyRegistered => {
                "This device already has a passkey for your account. Try another device."
                    .to_string()
            }
            Self::Failed(detail) => format!("The passkey prompt failed: {detail}. {what}"),
        }
    }
}

/// Ask the browser to create a passkey for the given challenge.
#[cfg(feature = "hydrate")]
pub async fn create(
    challenge: CreationChallengeResponse,
) -> Result<RegisterPublicKeyCredential, PromptError> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    let options: web_sys::CredentialCreationOptions = challenge.into();
    let window = web_sys::window().ok_or(PromptError::Unsupported)?;
    let promise = window
        .navigator()
        .credentials()
        .create_with_options(&options)
        .map_err(prompt_error)?;
    let value = JsFuture::from(promise).await.map_err(prompt_error)?;
    let credential: web_sys::PublicKeyCredential = value
        .dyn_into()
        .map_err(|_| PromptError::Failed("unexpected credential type".into()))?;
    Ok(RegisterPublicKeyCredential::from(credential))
}

#[cfg(not(feature = "hydrate"))]
pub async fn create(
    _challenge: CreationChallengeResponse,
) -> Result<RegisterPublicKeyCredential, PromptError> {
    Err(PromptError::Unsupported)
}

/// Ask the browser to sign in with one of the passkeys the challenge allows.
#[cfg(feature = "hydrate")]
pub async fn use_passkey(
    challenge: RequestChallengeResponse,
) -> Result<PublicKeyCredential, PromptError> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    let options: web_sys::CredentialRequestOptions = challenge.into();
    let window = web_sys::window().ok_or(PromptError::Unsupported)?;
    let promise = window
        .navigator()
        .credentials()
        .get_with_options(&options)
        .map_err(prompt_error)?;
    let value = JsFuture::from(promise).await.map_err(prompt_error)?;
    let credential: web_sys::PublicKeyCredential = value
        .dyn_into()
        .map_err(|_| PromptError::Failed("unexpected credential type".into()))?;
    Ok(PublicKeyCredential::from(credential))
}

#[cfg(not(feature = "hydrate"))]
pub async fn use_passkey(
    _challenge: RequestChallengeResponse,
) -> Result<PublicKeyCredential, PromptError> {
    Err(PromptError::Unsupported)
}

#[cfg(feature = "hydrate")]
fn prompt_error(err: wasm_bindgen::JsValue) -> PromptError {
    use wasm_bindgen::JsCast;
    match err.dyn_into::<web_sys::DomException>() {
        Ok(ex) => PromptError::from_dom_error(&ex.name(), ex.message()),
        Err(other) => {
            leptos::logging::error!("passkey prompt: {other:?}");
            PromptError::Failed("the browser reported an unexpected error".into())
        }
    }
}

/// Load `path` as a full page, so the server renders it with the new session.
pub fn go_to(path: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_href(path);
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::PromptError;

    #[test]
    fn the_browsers_errors_map_to_what_the_member_is_told() {
        let from = |name: &str| PromptError::from_dom_error(name, "the details".into());
        assert_eq!(from("NotAllowedError"), PromptError::Cancelled);
        assert_eq!(from("AbortError"), PromptError::Cancelled);
        assert_eq!(from("NotSupportedError"), PromptError::Unsupported);
        assert_eq!(from("InvalidStateError"), PromptError::AlreadyRegistered);
        assert_eq!(
            from("SecurityError"),
            PromptError::Failed("the details".into())
        );
    }

    #[test]
    fn messages_say_what_happened_and_what_to_do() {
        let what = "No account was created.";
        assert_eq!(
            PromptError::Cancelled.message(what),
            concat!(
                "The passkey prompt was cancelled or timed out. ",
                "No account was created. You can try again."
            )
        );
        assert_eq!(
            PromptError::Unsupported.message(what),
            "This browser does not support passkeys."
        );
        assert_eq!(
            PromptError::AlreadyRegistered.message(what),
            "This device already has a passkey for your account. Try another device."
        );
        assert_eq!(
            PromptError::Failed("the RP ID is invalid".into()).message(what),
            "The passkey prompt failed: the RP ID is invalid. No account was created."
        );
    }
}
