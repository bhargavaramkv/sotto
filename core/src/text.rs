//! Local transcript clean-up. Plain rules, no network, no model: they only remove hesitation sounds and stuttered
//! words and fix the spelling of known terms. Anything less certain is left as spoken.

use crate::settings::Mode;
use crate::store::Term;

/// Spoken forms of technical names that are unlikely to mean anything else.
const TECHNICAL: &[(&str, &str)] = &[
    ("c sharp", "C#"), ("f sharp", "F#"), ("c plus plus", "C++"), ("asp dot net", "ASP.NET"), ("asp.net", "ASP.NET"),
    ("dot net", ".NET"), ("java script", "JavaScript"), ("javascript", "JavaScript"), ("type script", "TypeScript"),
    ("typescript", "TypeScript"), ("node js", "Node.js"), ("node.js", "Node.js"), ("next js", "Next.js"), ("next.js", "Next.js"),
    ("kubernetes", "Kubernetes"), ("mongo db", "MongoDB"), ("mongodb", "MongoDB"), ("postgres", "Postgres"),
    ("postgresql", "PostgreSQL"), ("my sql", "MySQL"), ("mysql", "MySQL"), ("sqlite", "SQLite"), ("graph ql", "GraphQL"),
    ("graphql", "GraphQL"), ("git hub", "GitHub"), ("github", "GitHub"), ("git lab", "GitLab"), ("gitlab", "GitLab"),
    ("rest api", "REST API"), ("rest apis", "REST APIs"), ("api", "API"), ("apis", "APIs"), ("json", "JSON"), ("yaml", "YAML"),
    ("html", "HTML"), ("css", "CSS"), ("sql", "SQL"), ("http", "HTTP"), ("https", "HTTPS"), ("url", "URL"), ("urls", "URLs"),
    ("vs code", "VS Code"), ("power shell", "PowerShell"), ("powershell", "PowerShell"), ("ci cd", "CI/CD"), ("oauth", "OAuth"),
    ("nuget", "NuGet"), ("npm", "npm"), ("webpack", "webpack"), ("websocket", "WebSocket"), ("websockets", "WebSockets"),
];

/// Hesitation sounds. Words that also mean something ("like", "you know") are left alone.
fn is_filler(word: &str, language: &str) -> bool {
    let words: &[&str] = match language {
        "en" => &["um", "umm", "uh", "uhh", "uhm", "erm", "hmm", "mmm"],
        "ru" | "uk" => &["эм", "эмм", "ммм", "ээ", "эээ"],
        "de" => &["äh", "ähm", "öhm", "hmm"],
        "fr" => &["euh", "heu", "hmm"],
        "es" | "pt" | "it" => &["ehm", "hmm", "mmm"],
        _ => &[],
    };
    words.contains(&word)
}

/// Words nobody doubles on purpose ("the the"), unlike "very very" or "had had".
const STUTTER: &[&str] = &[
    "the", "a", "an", "i", "to", "of", "and", "in", "is", "it", "we", "he", "she", "they", "my", "your", "for", "with", "but",
    "this", "if", "at", "from", "can", "i'm", "it's",
];

/// Phrases to bias recognition toward: newest terms first.
pub fn phrases(terms: &[Term]) -> Vec<&str> {
    terms.iter().map(|t| t.term.as_str()).take(crate::asr::MAX_PHRASES).collect()
}

/// Apply the dictionary and the mode's local rules.
pub fn process(raw: &str, mode: Mode, language: &str, terms: &[Term]) -> String {
    let mut text = raw.trim().to_string();
    if mode != Mode::Verbatim {
        text = remove_disfluencies(&text, language);
    }
    if mode == Mode::Technical {
        let rules: Vec<_> = TECHNICAL.iter().map(|(from, to)| (from.to_string(), to.to_string())).collect();
        text = respell(&text, &hyphenated(rules));
    }
    // last, so the user's own spelling wins
    respell(&text, &dictionary_rules(terms))
}

/// Dictionary entries as replacements: each "heard as" form, the term in any casing, and CamelCase terms split into
/// words ("type script").
fn dictionary_rules(terms: &[Term]) -> Vec<(String, String)> {
    let mut rules = Vec::new();
    for t in terms {
        let mut forms: Vec<String> = t.heard_as.clone();
        forms.push(t.term.clone());
        let split = split_camel(&t.term);
        if split != t.term {
            forms.push(split);
        }
        rules.extend(forms.into_iter().map(|f| (f.to_lowercase(), t.term.clone())));
    }
    hyphenated(rules)
}

/// The recognizer writes some pairs with a hyphen: "C-sharp" for "C sharp".
fn hyphenated(mut rules: Vec<(String, String)>) -> Vec<(String, String)> {
    let more: Vec<_> = rules.iter().filter(|(f, _)| f.contains(' ')).map(|(f, t)| (f.replace(' ', "-"), t.clone())).collect();
    rules.extend(more);
    rules
}

fn split_camel(s: &str) -> String {
    let mut out = String::new();
    let mut lower = false;
    for c in s.chars() {
        if c.is_uppercase() && lower {
            out.push(' ');
        }
        lower = c.is_lowercase();
        out.push(c);
    }
    out
}

/// A word with the punctuation around it, which stays when the word is replaced.
struct Token<'a> {
    lead: &'a str,
    core: &'a str,
    trail: &'a str,
}

fn token(s: &str) -> Token<'_> {
    let inner = |c: char| c.is_alphanumeric() || matches!(c, '#' | '+' | '_' | '@' | '$');
    // a leading dot or a sign before a digit belongs to the word: ".NET", "-5"
    let lead_ok = |c: char| inner(c) || matches!(c, '.' | '-');
    let start = s.find(lead_ok).unwrap_or(s.len());
    let end = s.rfind(inner).map_or(start, |i| i + s[i..].chars().next().map_or(0, char::len_utf8));
    let end = end.max(start);
    Token { lead: &s[..start], core: &s[start..end], trail: &s[end..] }
}

/// Run `f` on the words of each line, keeping line breaks.
fn per_line(text: &str, mut f: impl FnMut(&[&str]) -> Vec<String>) -> String {
    text.split('\n').map(|line| f(&line.split_whitespace().collect::<Vec<_>>()).join(" ")).collect::<Vec<_>>().join("\n")
}

/// Replace whole words or runs of words, ignoring case. The longest match wins, and a run never crosses punctuation.
fn respell(text: &str, rules: &[(String, String)]) -> String {
    let rules: Vec<(Vec<&str>, &str)> = rules
        .iter()
        .map(|(from, to)| (from.split_whitespace().collect::<Vec<_>>(), to.as_str()))
        .filter(|(from, _)| !from.is_empty())
        .collect();
    if rules.is_empty() {
        return text.to_string();
    }
    per_line(text, |words| {
        let tokens: Vec<(Token, String)> = words.iter().map(|w| { let t = token(w); let l = t.core.to_lowercase(); (t, l) }).collect();
        let mut out = Vec::with_capacity(words.len());
        let mut i = 0;
        while i < words.len() {
            let matches = |from: &[&str]| {
                from.len() <= tokens.len() - i
                    && from.iter().enumerate().all(|(k, f)| {
                        let (t, lower) = &tokens[i + k];
                        lower == f && (k == 0 || t.lead.is_empty()) && (k + 1 == from.len() || t.trail.is_empty())
                    })
            };
            // later rules are not preferred over earlier ones of the same length
            let best = rules.iter().filter(|(from, _)| matches(from)).fold(None, |best: Option<&(Vec<&str>, &str)>, r| match best {
                Some(b) if b.0.len() >= r.0.len() => Some(b),
                _ => Some(r),
            });
            if let Some((from, to)) = best {
                let last = &tokens[i + from.len() - 1].0;
                out.push(format!("{}{to}{}", tokens[i].0.lead, last.trail));
                i += from.len();
                continue;
            }
            // possessives: "kubernetes's" and "postgres'"
            let (t, lower) = &tokens[i];
            let possessive = ["'s", "’s"].iter().find_map(|p| {
                let stem = lower.strip_suffix(p)?;
                rules.iter().find(|(from, _)| from.len() == 1 && from[0] == stem).map(|(_, to)| format!("{}{to}{p}{}", t.lead, t.trail))
            });
            out.push(possessive.unwrap_or_else(|| words[i].to_string()));
            i += 1;
        }
        out
    })
}

fn remove_disfluencies(text: &str, language: &str) -> String {
    per_line(text, |words| {
        let mut out: Vec<String> = Vec::with_capacity(words.len());
        let mut capitalize = false; // the sentence's first word was removed
        for w in words {
            let t = token(w);
            let lower = t.core.to_lowercase();
            if is_filler(&lower, language) {
                let starts = out.last().is_none_or(|p| p.ends_with(['.', '!', '?', '…']));
                capitalize |= starts && t.core.starts_with(char::is_uppercase);
                let end: String = t.trail.chars().filter(|c| matches!(c, '.' | '!' | '?')).collect();
                match out.last_mut() {
                    // "the end, um." keeps its full stop
                    Some(p) if !starts && !end.is_empty() => {
                        p.truncate(p.trim_end_matches([',', ';']).len());
                        p.push_str(&end);
                    }
                    // "I, uh, think": the commas only set the filler apart
                    Some(p) if !starts && t.trail.starts_with(',') && p.ends_with(',') => {
                        p.pop();
                    }
                    _ => {}
                }
                continue;
            }
            if let Some(p) = out.last_mut() {
                let before = token(p);
                let again = before.core.to_lowercase() == lower && matches!(before.trail, "" | "," | "-" | "—" | "...");
                if again && t.lead.is_empty() && language == "en" && STUTTER.contains(&lower.as_str()) {
                    *p = format!("{}{}{}", before.lead, before.core, t.trail);
                    continue;
                }
            }
            out.push(if capitalize { capitalized(w) } else { w.to_string() });
            capitalize = false;
        }
        out
    })
}

fn capitalized(w: &str) -> String {
    let mut chars = w.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(term: &str, heard: &[&str]) -> Term {
        Term { id: 0, term: term.into(), heard_as: heard.iter().map(|s| s.to_string()).collect() }
    }

    fn clean(s: &str) -> String {
        process(s, Mode::Clean, "en", &[])
    }

    #[test]
    fn removes_hesitation() {
        assert_eq!(clean("Um, so I, uh, think we should go."), "So I think we should go.");
        assert_eq!(clean("That is the end, um."), "That is the end.");
        assert_eq!(clean("Okay. Uh, next one."), "Okay. Next one.");
        assert_eq!(clean("First, um, second, third."), "First second, third.");
        assert_eq!(clean("Um."), "");
        assert_eq!(clean("Wait, hmm, no"), "Wait no");
    }

    #[test]
    fn keeps_meaningful_words() {
        for s in ["I like it, you know.", "He had had enough.", "That's very very good.", "It was so so.", "An umbrella, er, the ER."] {
            assert_eq!(clean(s), s);
        }
    }

    #[test]
    fn collapses_stutter() {
        assert_eq!(clean("I I want the, the blue one."), "I want the blue one.");
        assert_eq!(clean("Give it to to. To me."), "Give it to. To me.");
    }

    #[test]
    fn verbatim_changes_nothing_but_dictionary() {
        assert_eq!(process("Um, the the c sharp code", Mode::Verbatim, "en", &[]), "Um, the the c sharp code");
        assert_eq!(process("ask priya", Mode::Verbatim, "en", &[term("Priya", &[])]), "ask Priya");
    }

    #[test]
    fn technical_names() {
        let t = |s| process(s, Mode::Technical, "en", &[]);
        assert_eq!(t("Use C sharp, dot net and mongo DB."), "Use C#, .NET and MongoDB.");
        assert_eq!(t("The asp dot net rest api returns json."), "The ASP.NET REST API returns JSON.");
        assert_eq!(t("Kubernetes's C# and .NET stay."), "Kubernetes's C# and .NET stay.");
        assert_eq!(t("The C-sharp client."), "The C# client.");
        // not across punctuation, and not inside words
        assert_eq!(t("In the key of c. Sharp knives, capital, rapid."), "In the key of c. Sharp knives, capital, rapid.");
    }

    #[test]
    fn dictionary() {
        let d = [term("Kubernetes", &["cooper netties"]), term("TypeScript", &[]), term("Anaya", &["a naya"])];
        let p = |s| process(s, Mode::Clean, "en", &d);
        assert_eq!(p("Deploy to cooper netties, please."), "Deploy to Kubernetes, please.");
        assert_eq!(p("(type script) and typescript's types"), "(TypeScript) and TypeScript's types");
        assert_eq!(p("Cooper, netties"), "Cooper, netties");
        assert_eq!(p("scripts of this type"), "scripts of this type");
        // the user's spelling beats the built-in one
        assert_eq!(process("our api", Mode::Technical, "en", &[term("Api", &[])]), "our Api");
    }

    #[test]
    fn keeps_line_breaks() {
        assert_eq!(clean("One, um, two.\n\nThree."), "One two.\n\nThree.");
    }

    #[test]
    fn other_scripts_survive() {
        assert_eq!(process("Эм, привет, мир!", Mode::Clean, "ru", &[]), "Привет, мир!");
        assert_eq!(process("你好，世界。", Mode::Clean, "zh", &[]), "你好，世界。");
    }
}
