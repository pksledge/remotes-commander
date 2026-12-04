//! Peer ID rules: a-z, A-Z, 0-9, '-' and '_'; first a letter; 6 to 16 long
//! (RustDesk's own explanation text). Purely numeric IDs, as the server hands
//! out, are accepted too.

pub const ID_MIN_LEN: usize = 6;
pub const ID_MAX_LEN: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdError {
    Length,
    FirstChar,
    BadChar(char),
}

impl std::fmt::Display for IdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IdError::Length => write!(f, "Länge {ID_MIN_LEN} bis {ID_MAX_LEN}"),
            IdError::FirstChar => write!(f, "beginnt mit Buchstabe"),
            IdError::BadChar(c) => write!(f, "Zeichen '{c}' nicht erlaubt"),
        }
    }
}

/// Removes the spaces RustDesk shows in numeric IDs ("123 456 789").
pub fn normalize(id: &str) -> String {
    id.chars().filter(|c| !c.is_whitespace()).collect()
}

pub fn validate_id(id: &str) -> Result<String, IdError> {
    let id = normalize(id);
    let n = id.chars().count();
    if !(ID_MIN_LEN..=ID_MAX_LEN).contains(&n) && !(id.chars().all(|c| c.is_ascii_digit()) && n >= ID_MIN_LEN) {
        return Err(IdError::Length);
    }
    if let Some(c) = id.chars().find(|c| !(c.is_ascii_alphanumeric() || *c == '-' || *c == '_')) {
        return Err(IdError::BadChar(c));
    }
    let numeric = id.chars().all(|c| c.is_ascii_digit());
    if !numeric && !id.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return Err(IdError::FirstChar);
    }
    Ok(id)
}

/// Shows a numeric ID in groups of three, as RustDesk does.
pub fn display(id: &str) -> String {
    if !id.chars().all(|c| c.is_ascii_digit()) {
        return id.to_string();
    }
    let chars: Vec<char> = id.chars().collect();
    chars.chunks(3).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rules() {
        assert!(validate_id("123 456 789").is_ok());
        assert!(validate_id("buero-pc").is_ok());
        assert_eq!(validate_id("1abcdef"), Err(IdError::FirstChar));
        assert_eq!(validate_id("abc"), Err(IdError::Length));
        assert_eq!(validate_id("abc.def"), Err(IdError::BadChar('.')));
        assert_eq!(display("123456789"), "123 456 789");
    }
}
