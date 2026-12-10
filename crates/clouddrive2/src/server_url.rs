use std::fmt;
use std::str::FromStr;

use url::Url;

use crate::Error;

/// A validated CloudDrive2 server URL, such as `http://192.168.1.10:19798`.
///
/// Accepted: `http` or `https` with a host and optional port. A path prefix
/// is kept, for a server behind a reverse proxy that maps it to a
/// subdirectory. Rejected: a user name or password, a query and a fragment.
/// The normalised form has no trailing slash. Error messages never quote the
/// input, which may hold a password.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServerUrl(String);

impl ServerUrl {
    pub fn parse(input: &str) -> Result<Self, Error> {
        let url = Url::parse(input.trim())
            .map_err(|_| Error::InvalidServerUrl("enter a full URL such as http://host:19798"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(Error::InvalidServerUrl(
                "the URL must start with http:// or https://",
            ));
        }
        if url.host_str().is_none_or(str::is_empty) {
            return Err(Error::InvalidServerUrl("the URL has no host"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(Error::InvalidServerUrl(
                "the URL must not contain a user name or password",
            ));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(Error::InvalidServerUrl(
                "the URL must not contain a query or fragment",
            ));
        }
        Ok(Self(url.as_str().trim_end_matches('/').to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A URL already in normalised form, such as the fake server's.
    #[cfg(any(test, feature = "fake-server"))]
    pub(crate) fn from_normalized(url: String) -> Self {
        Self(url)
    }

    /// The gRPC-Web endpoint of `method` on the CloudDrive2 file service.
    pub(crate) fn method_url(&self, method: &str) -> String {
        format!("{}/clouddrive.CloudDriveFileSrv/{method}", self.0)
    }
}

impl FromStr for ServerUrl {
    type Err = Error;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse(input)
    }
}

impl fmt::Display for ServerUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
