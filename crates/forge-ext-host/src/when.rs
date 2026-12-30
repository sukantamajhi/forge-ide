//! `when` clauses: the conditions under which an extension's views, menu entries and commands are there.
//!
//! The grammar is VS Code's: `||`, `&&`, `!` and parentheses over keys, comparisons of a key with a value (`==`, `!=`,
//! `<`, `<=`, `>`, `>=`), a regular expression (`=~ /x/i`) and membership of a list (`in`, `not in`).

use std::cell::RefCell;
use std::collections::HashMap;

use serde_json::Value;

/// Whether `clause` holds, with `key` giving the value of a context key (`Null` for one that is not set). A clause that
/// cannot be read holds, as it does in VS Code: a mistake in it does not hide what it belongs to.
pub fn holds(clause: &str, key: &dyn Fn(&str) -> Value) -> bool {
    if clause.trim().is_empty() {
        return true;
    }
    let mut parser = Parser { rest: clause, key };
    match parser.any() {
        Some(result) if parser.rest.trim().is_empty() => result,
        _ => true,
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Patterns are read once: the menus of a tree are looked up for each of its rows.
fn matches(pattern: &str, text: &str) -> bool {
    thread_local!(static READ: RefCell<HashMap<String, Option<regex::Regex>>> = RefCell::default());
    READ.with_borrow_mut(|read| {
        if !read.contains_key(pattern) {
            read.insert(pattern.to_owned(), regex::Regex::new(pattern).ok());
        }
        read[pattern].as_ref().is_some_and(|r| r.is_match(text))
    })
}

struct Parser<'a> {
    rest: &'a str,
    key: &'a dyn Fn(&str) -> Value,
}

impl<'a> Parser<'a> {
    fn eat(&mut self, token: &str) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(token) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    /// `token` as a word of its own.
    fn eat_word(&mut self, token: &str) -> bool {
        let trimmed = self.rest.trim_start();
        match trimmed.strip_prefix(token) {
            Some(rest) if rest.starts_with(char::is_whitespace) => {
                self.rest = rest;
                true
            }
            _ => false,
        }
    }

    // Both sides are always read, since what is left must be read too.
    fn any(&mut self) -> Option<bool> {
        let mut result = self.all()?;
        while self.eat("||") {
            result |= self.all()?;
        }
        Some(result)
    }

    fn all(&mut self) -> Option<bool> {
        let mut result = self.one()?;
        while self.eat("&&") {
            result &= self.one()?;
        }
        Some(result)
    }

    fn one(&mut self) -> Option<bool> {
        if self.eat("!") {
            return self.one().map(|b| !b);
        }
        if self.eat("(") {
            let inside = self.any()?;
            return self.eat(")").then_some(inside);
        }
        let name = self.word()?;
        match name {
            "true" => return Some(true),
            "false" => return Some(false),
            _ => {}
        }
        let value = (self.key)(name);
        if self.eat("=~") {
            let pattern = self.pattern()?;
            // Rust reads nearly all of JavaScript's patterns; one it does not read (looking around) matches nothing.
            return Some(matches(&pattern, &text(&value)));
        }
        if self.eat("===") || self.eat("==") {
            return Some(equals(&value, self.value()?));
        }
        if self.eat("!==") || self.eat("!=") {
            return Some(!equals(&value, self.value()?));
        }
        for (sign, test) in [("<=", f64::le as fn(&f64, &f64) -> bool), (">=", f64::ge), ("<", f64::lt), (">", f64::gt)] {
            if self.eat(sign) {
                let (left, right) = (text(&value).parse::<f64>(), self.value()?.parse::<f64>());
                return Some(matches!((left, right), (Ok(l), Ok(r)) if test(&l, &r)));
            }
        }
        if self.eat_word("in") {
            return self.word().map(|list| contains(&(self.key)(list), &value));
        }
        if self.eat_word("not") {
            return if self.eat_word("in") { self.word().map(|list| !contains(&(self.key)(list), &value)) } else { None };
        }
        Some(truthy(&value))
    }

    fn word(&mut self) -> Option<&'a str> {
        self.rest = self.rest.trim_start();
        let end = self.rest.find(|c: char| c.is_whitespace() || "()=!<>&|'\"".contains(c)).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        (!word.is_empty()).then_some(word)
    }

    fn value(&mut self) -> Option<&'a str> {
        for quote in ['\'', '"'] {
            if self.eat(quote.encode_utf8(&mut [0; 4])) {
                let end = self.rest.find(quote)?;
                let inside = &self.rest[..end];
                self.rest = &self.rest[end + 1..];
                return Some(inside);
            }
        }
        self.word()
    }

    /// `/pattern/flags`, as a pattern for the regex crate.
    fn pattern(&mut self) -> Option<String> {
        if !self.eat("/") {
            return None;
        }
        let (mut escaped, mut in_class) = (false, false);
        let end = self.rest.char_indices().find_map(|(i, c)| {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '[' => in_class = true,
                ']' => in_class = false,
                '/' if !in_class => return Some(i),
                _ => {}
            }
            None
        })?;
        // `\/` is only needed between slashes.
        let body = self.rest[..end].replace("\\/", "/");
        let after = &self.rest[end + 1..];
        let flags = after.len() - after.trim_start_matches(|c: char| c.is_ascii_lowercase()).len();
        let known: String = after[..flags].chars().filter(|c| "ims".contains(*c)).collect();
        self.rest = &after[flags..];
        Some(if known.is_empty() { body } else { format!("(?{known}){body}") })
    }
}

/// `x == true` asks whether `x` is set, whatever it is set to.
fn equals(value: &Value, wanted: &str) -> bool {
    match wanted {
        "true" => truthy(value),
        "false" => !truthy(value),
        _ => !value.is_null() && text(value) == wanted,
    }
}

fn contains(list: &Value, item: &Value) -> bool {
    match list {
        Value::Array(items) => items.contains(item),
        Value::Object(keys) => keys.contains_key(&text(item)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(clause: &str) -> bool {
        holds(clause, &|key| match key {
            "view" => json!("npm"),
            "viewItem" => json!("script.debuggable"),
            "on" => json!(true),
            "off" => json!(false),
            "count" => json!(3),
            "list" => json!(["npm", "gulp"]),
            "keys" => json!({ "npm": 1 }),
            "config.a.b" => json!("x y"),
            _ => Value::Null,
        })
    }

    #[test]
    fn keys_are_compared_with_values() {
        for yes in ["", "on", "!off", "!missing", "view == npm", "view == 'npm'", "view=='npm'", "view != gulp", "missing != x", "on == true", "off == false", "missing == false", "config.a.b == 'x y'", "true", "!false", "count == 3"] {
            assert!(check(yes), "{yes}");
        }
        for no in ["off", "missing", "!on", "view == gulp", "view != 'npm'", "missing == x", "on == false", "false", "count == 4"] {
            assert!(!check(no), "{no}");
        }
    }

    #[test]
    fn conditions_are_joined_the_usual_way() {
        assert!(check("view == npm && viewItem == script.debuggable"));
        assert!(!check("view == npm && off"));
        assert!(check("off || view == npm"));
        assert!(check("on || off && off"), "`&&` goes first");
        assert!(!check("(on || off) && off"));
        assert!(check("!(off || missing) && on"));
        assert!(check("on&&!off"));
    }

    #[test]
    fn patterns_numbers_and_lists() {
        assert!(check("viewItem =~ /^script/"));
        assert!(check("viewItem =~ /DEBUG/i && on"));
        assert!(!check("viewItem =~ /DEBUG/"));
        assert!(check(r"viewItem =~ /^(script|task)\.(debuggable|other)$/ || off"));
        assert!(check("viewItem =~ /[/.]/"), "a slash in a class does not end the pattern");
        assert!(!check("missing =~ /x/"));
        assert!(!check("viewItem =~ /(?=script)/"), "not a pattern Rust reads");
        assert!(check("count > 2") && check("count <= 3") && !check("count < 3") && !check("view > 1"));
        assert!(check("view in list") && check("view in keys") && !check("viewItem in list") && check("viewItem not in list"));
    }

    #[test]
    fn a_clause_that_cannot_be_read_hides_nothing() {
        for broken in ["view ==", "(on", "&& on", "off off", "viewItem =~ x", "view not list"] {
            assert!(check(broken), "{broken}");
        }
    }
}
