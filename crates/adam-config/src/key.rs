//! One row of the table: a setting's key, its variable, its kind.

use std::fmt;

/// What a key holds. The loader turns the file's value into the text the variable would carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    /// A string.
    String,
    /// An integer.
    Int,
    /// A number.
    Float,
    /// `true` or `false`.
    Bool,
    /// A list of strings, carried as a comma-separated variable.
    List,
    /// Any JSON value, carried as compact JSON. References are not expanded inside it.
    Json,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Kind::String => "a string",
            Kind::Int => "an integer",
            Kind::Float => "a number",
            Kind::Bool => "a boolean",
            Kind::List => "a list of strings",
            Kind::Json => "a JSON value",
        })
    }
}

/// Whether a key holds a secret, and so may only be written as a reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Secret {
    /// Not a secret.
    No,
    /// A secret: the value must contain a `${VAR}` or `${file:/path}` reference, with no default.
    Always,
    /// A URL that is a secret only when it carries a password (userinfo or `password=`): the
    /// password must then be a reference. A URL without one may be literal.
    UrlPassword,
}

/// A setting: the key in the file, the variable that overrides it, and how to read it.
///
/// A table is a `&[Key]`; the loader reads nothing that is not in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    /// The dotted, snake_case key: `model.base_url`.
    pub key: &'static str,
    /// The variable that overrides it, today's name: `MODEL_BASE_URL`.
    pub var: &'static str,
    /// What it holds.
    pub kind: Kind,
    /// Whether it may only be a reference.
    pub secret: Secret,
    /// The value when neither the file nor the environment gives one.
    pub default: Option<&'static str>,
    /// Whether a variable that is set and blank is a value (the empty string) and not unset, and
    /// whether a reference may resolve to nothing. For the few settings that may be empty.
    pub allow_empty: bool,
}

impl Key {
    /// A plain setting.
    pub const fn new(key: &'static str, var: &'static str, kind: Kind) -> Self {
        Self {
            key,
            var,
            kind,
            secret: Secret::No,
            default: None,
            allow_empty: false,
        }
    }

    /// Mark it as a secret (a reference only).
    pub const fn secret(mut self) -> Self {
        self.secret = Secret::Always;
        self
    }

    /// Mark it as a URL whose password, if any, must be a reference.
    pub const fn url_password(mut self) -> Self {
        self.secret = Secret::UrlPassword;
        self
    }

    /// Give it a built-in default.
    pub const fn default_value(mut self, value: &'static str) -> Self {
        self.default = Some(value);
        self
    }

    /// Allow it to be empty.
    pub const fn allow_empty(mut self) -> Self {
        self.allow_empty = true;
        self
    }
}
