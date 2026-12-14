use std::collections::BTreeSet;

use async_trait::async_trait;
use entrevoix_core::domain::{AuthenticationMode, PortError, ProviderConfiguration};
use entrevoix_core::ports::RemoteModelDiscovering;
use serde::Deserialize;

use crate::safe_network_session::{data, decoding_error, is_success, safe_client, secret_header};

/// Lists the models of an OpenAI-compatible `GET models` endpoint.
#[derive(Clone, Copy, Debug, Default)]
pub struct RemoteModelCatalogClient;

impl RemoteModelCatalogClient {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl RemoteModelDiscovering for RemoteModelCatalogClient {
    async fn discover_models(
        &self,
        configuration: &ProviderConfiguration,
        api_key: &str,
    ) -> Result<Vec<String>, PortError> {
        let mut discovery = configuration.clone();
        let path = configuration.path.trim();
        discovery.path = if path.is_empty() { "models" } else { path }.to_owned();
        let url = discovery.endpoint_url().ok_or_else(catalog_error)?;
        let mut request = safe_client(configuration.timeout)?.get(url);
        let header = match configuration.authentication {
            AuthenticationMode::Bearer => {
                if api_key.trim().is_empty() {
                    return Err(catalog_error());
                }
                Some(("Authorization", format!("Bearer {api_key}")))
            }
            AuthenticationMode::ApiKey => {
                if api_key.trim().is_empty() || configuration.custom_header_name.trim().is_empty() {
                    return Err(catalog_error());
                }
                Some((
                    configuration.custom_header_name.as_str(),
                    api_key.to_owned(),
                ))
            }
            AuthenticationMode::None => None,
        };
        if let Some((name, value)) = header {
            let (name, value) = secret_header(name, &value).ok_or_else(catalog_error)?;
            request = request.header(name, value);
        }

        let (status, data) = data(request).await?;
        if !is_success(status) {
            return Err(catalog_error());
        }
        let response: Response = serde_json::from_slice(&data).map_err(|_| decoding_error())?;
        let unique: BTreeSet<String> = response
            .data
            .into_iter()
            .map(|model| model.id)
            .filter(|id| !id.is_empty())
            .collect();
        let mut models: Vec<String> = unique.into_iter().collect();
        // shortcut: Unicode lowercase instead of Foundation's localized case-insensitive compare.
        models.sort_by_key(|id| id.to_lowercase());
        Ok(models)
    }
}

#[derive(Deserialize)]
struct Response {
    data: Vec<Model>,
}

#[derive(Deserialize)]
struct Model {
    id: String,
}

fn catalog_error() -> PortError {
    PortError::failed(
        "Could not load the provider model catalogue.",
        "Model catalogue request failed.",
    )
}
