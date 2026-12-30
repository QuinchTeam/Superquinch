use superquinch_core::sensitive;

use crate::Error;

const MAX_QUERY: usize = 512;
const MAX_TERMS: usize = 8;
const MAX_TERM: usize = 64;

/// Tokenize without interpreting full-text search syntax. The database owner
/// must still quote each token as a literal and bind the complete expression.
pub fn terms(query: &str) -> Result<Vec<String>, Error> {
    if query.len() > MAX_QUERY || query.chars().any(char::is_control) {
        return Err(Error::Query);
    }
    if sensitive(query) {
        return Err(Error::Sensitive);
    }
    let mut terms = Vec::new();
    for word in words(query) {
        let term = lower(word);
        if word.len() > MAX_TERM || !valid_term(&term) {
            return Err(Error::Query);
        }
        if !terms.contains(&term) {
            if terms.len() == MAX_TERMS {
                return Err(Error::Query);
            }
            terms.push(term);
        }
    }
    if terms.is_empty() {
        Err(Error::Query)
    } else {
        Ok(terms)
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

fn lower(word: &str) -> String {
    word.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn valid_term(term: &str) -> bool {
    (1..=MAX_TERM).contains(&term.len())
        && term.chars().all(char::is_alphanumeric)
        && lower(term) == term
        && !sensitive(term)
}

pub(super) fn validate(terms: &[String]) -> Result<(), Error> {
    if terms.len() > MAX_TERMS
        || terms
            .iter()
            .enumerate()
            .any(|(i, t)| !valid_term(t) || terms[..i].contains(t))
    {
        return Err(Error::Query);
    }
    Ok(())
}

pub(super) fn relevance(body: &str, terms: &[String]) -> u32 {
    if terms.is_empty() {
        return 0;
    }
    let mut matches = 0u8;
    for word in words(body) {
        let normalized = lower(word);
        if let Some(i) = terms.iter().position(|term| term == &normalized) {
            matches |= 1 << i;
        }
    }
    matches.count_ones()
}
