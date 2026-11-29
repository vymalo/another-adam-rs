//! `${VAR}`, `${VAR:-default}`, `${file:/abs/path}` and `$${`, in one pass.
//!
//! The output is built apart from the input and a substituted value is appended, never scanned:
//! `${A}` where `A` holds `${B}` gives the text `${B}`.

use std::fs::File;
use std::io::Read as _;
use std::path::PathBuf;

use crate::error::RefFileReason;
use crate::{Lookup, MAX_REF_FILE_BYTES};

/// What a reference could not do. The key is added by the caller.
#[derive(Debug)]
pub(crate) enum RefProblem {
    Malformed {
        offset: usize,
    },
    VarUnset {
        name: String,
    },
    DefaultInSecret,
    File {
        path: PathBuf,
        reason: RefFileReason,
    },
}

pub(crate) struct Interpolated {
    pub text: String,
    /// Whether at least one reference was substituted.
    pub had_ref: bool,
}

pub(crate) struct Cx<'a> {
    pub env: &'a dyn Lookup,
    pub allow_defaults: bool,
    pub allow_empty: bool,
}

pub(crate) fn interpolate(raw: &str, cx: &Cx<'_>) -> Result<Interpolated, RefProblem> {
    let mut out = String::with_capacity(raw.len());
    let mut had_ref = false;
    let mut rest = raw;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let offset = raw.len() - rest.len() + i;
        let after = &rest[i + 1..];
        if let Some(tail) = after.strip_prefix("${") {
            // `$${` is a literal `${`.
            out.push_str("${");
            rest = tail;
        } else if let Some(body_and_rest) = after.strip_prefix('{') {
            let Some(end) = body_and_rest.find('}') else {
                return Err(RefProblem::Malformed { offset });
            };
            let body = &body_and_rest[..end];
            let value = resolve(body, cx, offset)?;
            out.push_str(&value);
            had_ref = true;
            rest = &body_and_rest[end + 1..];
        } else {
            out.push('$');
            rest = after;
        }
    }
    out.push_str(rest);
    Ok(Interpolated { text: out, had_ref })
}

fn resolve(body: &str, cx: &Cx<'_>, offset: usize) -> Result<String, RefProblem> {
    if let Some(path) = body.strip_prefix("file:") {
        return read_ref_file(path, cx.allow_empty);
    }
    let (name, default) = match body.split_once(":-") {
        Some((n, d)) => (n, Some(d)),
        None => (body, None),
    };
    if !valid_name(name) {
        return Err(RefProblem::Malformed { offset });
    }
    if default.is_some() && !cx.allow_defaults {
        return Err(RefProblem::DefaultInSecret);
    }
    match cx.env.get(name) {
        Some(v) if !v.trim().is_empty() => Ok(v),
        Some(_) if cx.allow_empty && default.is_none() => Ok(String::new()),
        _ => default
            .map(str::to_owned)
            .ok_or_else(|| RefProblem::VarUnset {
                name: name.to_owned(),
            }),
    }
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn read_ref_file(path: &str, allow_empty: bool) -> Result<String, RefProblem> {
    let fail = |reason| RefProblem::File {
        path: PathBuf::from(path),
        reason,
    };
    if !path.starts_with('/') {
        return Err(fail(RefFileReason::NotAbsolute));
    }
    let file = File::open(path).map_err(|_| fail(RefFileReason::Unreadable))?;
    let mut buf = Vec::new();
    file.take(MAX_REF_FILE_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|_| fail(RefFileReason::Unreadable))?;
    if buf.len() > MAX_REF_FILE_BYTES {
        return Err(fail(RefFileReason::TooLarge));
    }
    let text = String::from_utf8(buf).map_err(|_| fail(RefFileReason::NotUtf8))?;
    let text = text.trim_end_matches(['\n', '\r']).to_owned();
    if text.is_empty() && !allow_empty {
        return Err(fail(RefFileReason::Empty));
    }
    Ok(text)
}
