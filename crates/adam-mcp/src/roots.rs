//! [`ExtraRoots`]: certificates the deployment trusts for its MCP servers and the thread-tools
//! endpoint, beside the default roots. The HTTP client of every `http` server is built with them,
//! so a server in the cluster with a certificate from a private CA can be reached over `https`
//! without `MCP_ALLOW_INSECURE`.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use adam_error::{Classify, ErrorClass};

/// The largest CA file [`ExtraRoots::read`] reads: 1 MiB, far above any bundle of roots.
pub const MAX_CA_FILE_BYTES: u64 = 1 << 20;

/// A CA file that cannot be used. The text says why and never repeats the file's content.
#[derive(Debug, thiserror::Error)]
pub enum RootsError {
    /// The file cannot be read.
    #[error("it cannot be read: {0}")]
    Unreadable(#[source] std::io::Error),
    /// The file is larger than [`MAX_CA_FILE_BYTES`].
    #[error("it is larger than {limit} bytes")]
    TooLarge {
        /// The cap, [`MAX_CA_FILE_BYTES`].
        limit: u64,
    },
    /// The text is not PEM, or holds no certificate, or one the TLS backend refuses.
    #[error("{0}")]
    Invalid(String),
}

impl Classify for RootsError {
    fn class(&self) -> ErrorClass {
        ErrorClass::Invalid
    }
}

/// Certificates trusted for MCP servers beside the default roots: the PEM bundle of `MCP_CA_FILE`,
/// for [`McpPolicy::trust_roots`](crate::McpPolicy::trust_roots). Only the HTTP clients of this
/// crate trust them. `Debug` says how many.
#[derive(Clone)]
pub struct ExtraRoots {
    pem: Arc<[u8]>,
    certs: Arc<Vec<reqwest::Certificate>>,
}

impl PartialEq for ExtraRoots {
    fn eq(&self, other: &Self) -> bool {
        self.pem == other.pem
    }
}

impl Eq for ExtraRoots {}

impl ExtraRoots {
    /// The certificates of a PEM bundle. Checked here, with the TLS backend, so a bad file fails at
    /// startup and never at the first call.
    ///
    /// # Errors
    ///
    /// [`RootsError::Invalid`] when the text is not PEM, holds no certificate, or holds one the
    /// TLS backend refuses.
    pub fn from_pem(pem: &[u8]) -> Result<Self, RootsError> {
        let certs = reqwest::Certificate::from_pem_bundle(pem)
            .map_err(|e| RootsError::Invalid(format!("it is not PEM ({})", e.without_url())))?;
        if certs.is_empty() {
            return Err(RootsError::Invalid("it holds no certificate".to_owned()));
        }
        // Build a client once with them: the backend refuses a bad certificate here, not at a call.
        reqwest::Client::builder()
            .tls_certs_merge(certs.iter().cloned())
            .timeout(Duration::from_secs(1))
            .build()
            .map_err(|e| {
                RootsError::Invalid(format!(
                    "it holds a certificate the TLS backend refuses ({})",
                    e.without_url()
                ))
            })?;
        Ok(Self {
            pem: pem.into(),
            certs: Arc::new(certs),
        })
    }

    /// The certificates of the PEM file at `path`.
    ///
    /// # Errors
    ///
    /// [`RootsError::Unreadable`] when the file cannot be read, [`RootsError::TooLarge`] for a file
    /// over [`MAX_CA_FILE_BYTES`] (not read past the cap), or as [`from_pem`](Self::from_pem).
    pub fn read(path: &std::path::Path) -> Result<Self, RootsError> {
        use std::io::Read as _;
        let file = std::fs::File::open(path).map_err(RootsError::Unreadable)?;
        let mut pem = Vec::new();
        file.take(MAX_CA_FILE_BYTES + 1)
            .read_to_end(&mut pem)
            .map_err(RootsError::Unreadable)?;
        if pem.len() as u64 > MAX_CA_FILE_BYTES {
            return Err(RootsError::TooLarge {
                limit: MAX_CA_FILE_BYTES,
            });
        }
        Self::from_pem(&pem)
    }

    /// How many certificates.
    #[must_use]
    pub fn len(&self) -> usize {
        self.certs.len()
    }

    /// Whether there is none: true for [`Default`] only.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.certs.is_empty()
    }

    /// The certificates, for a client builder.
    pub(crate) fn certificates(&self) -> impl Iterator<Item = reqwest::Certificate> + '_ {
        self.certs.iter().cloned()
    }
}

impl Default for ExtraRoots {
    /// No extra root: the default roots only.
    fn default() -> Self {
        Self {
            pem: Arc::from(&[][..]),
            certs: Arc::new(Vec::new()),
        }
    }
}

impl fmt::Debug for ExtraRoots {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ExtraRoots")
            .field(&self.certs.len())
            .finish()
    }
}
