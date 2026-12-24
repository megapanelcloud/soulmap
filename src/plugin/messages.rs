//! Texts for players in their language (`lang/`), in English for the console.

use std::collections::HashMap;
use std::sync::OnceLock;

use soulshale_plugin::prelude::*;
use soulshale_plugin::{ClickEvent, HoverEvent, Sender, TextColor};

const ENGLISH: &str = include_str!("../../lang/en_us.json");

/// The colours of texts, of values in them, of the name and of links, of separators and of
/// problems.
const TEXT: &str = "#b4b4b4";
const VALUE: &str = "#ffffff";
const ACCENT: &str = "#f1ad71";
const MUTED: &str = "#666666";
const ERROR: &str = "#ff6b5e";

/// Stands before every answer.
const NAME: &str = "SoulMap";

fn english(key: &str) -> &'static str {
    static TEXTS: OnceLock<HashMap<String, String>> = OnceLock::new();
    let texts = TEXTS.get_or_init(|| serde_json::from_str(ENGLISH).unwrap_or_default());
    texts.get(key).map_or("", String::as_str)
}

/// Fills `%s` in order; `%%` is a percent sign.
fn fill(pattern: &str, args: &[String]) -> String {
    let mut out = String::new();
    let mut args = args.iter();
    let mut parts = pattern.split('%');
    out.push_str(parts.next().unwrap_or(""));
    while let Some(part) = parts.next() {
        if let Some(rest) = part.strip_prefix('s') {
            out.push_str(args.next().map_or("", String::as_str));
            out.push_str(rest);
        } else {
            out.push('%');
            // "%%": the empty part between the two; the text goes on after it.
            out.push_str(if part.is_empty() {
                parts.next().unwrap_or("")
            } else {
                part
            });
        }
    }
    out
}

/// What stands for a `%s`.
#[derive(Clone, Debug)]
enum Arg {
    Text(String),
    Message(Message),
}

/// A text by its key in `lang/`.
#[derive(Clone, Debug)]
pub struct Message {
    key: &'static str,
    args: Vec<Arg>,
    color: &'static str,
    /// Opened, or typed into the chat, on a click.
    click: Option<Box<ClickEvent>>,
    hover: Option<Box<Message>>,
    /// Shown before the text as it is.
    lead: Option<String>,
    /// A line below an answer: without the name in front.
    line: bool,
}

/// A text by its key.
pub fn message(key: &'static str) -> Message {
    Message {
        key,
        args: Vec::new(),
        color: TEXT,
        click: None,
        hover: None,
        lead: None,
        line: false,
    }
}

/// A text about a mistake.
pub fn problem(key: &'static str) -> Message {
    Message {
        color: ERROR,
        ..message(key)
    }
}

impl Message {
    /// The value of the next `%s`.
    pub fn arg(mut self, value: impl ToString) -> Message {
        self.args.push(Arg::Text(value.to_string()));
        self
    }

    /// A text that is translated too as the next `%s`.
    pub fn arg_key(mut self, key: &'static str) -> Message {
        self.args.push(Arg::Message(message(key)));
        self
    }

    fn english(&self) -> String {
        let args: Vec<String> = self
            .args
            .iter()
            .map(|arg| match arg {
                Arg::Text(text) => text.clone(),
                Arg::Message(message) => message.english(),
            })
            .collect();
        fill(english(self.key), &args)
    }

    /// Opens an address on a click.
    pub fn opens(mut self, url: &str) -> Message {
        self.click = Some(Box::new(ClickEvent::OpenUrl(url.to_owned())));
        self.hover = Some(Box::new(message("soulmap.link.hover").arg(url)));
        self
    }

    /// Types a command into the chat on a click.
    pub fn types(mut self, command: &str) -> Message {
        let typed = typed(command);
        self.hover = Some(Box::new(message("soulmap.command.hover").arg(&typed)));
        self.click = Some(Box::new(ClickEvent::SuggestCommand(typed)));
        self
    }

    /// A line of a help that shows a command before the text; a click types it.
    pub fn command(mut self, command: &str) -> Message {
        self.lead = Some(command.to_owned());
        self.line().types(command)
    }

    /// A line of a list: without the name in front.
    pub fn line(mut self) -> Message {
        self.line = true;
        self
    }

    /// The text itself in its colours.
    fn body(&self) -> Component {
        let args = self.args.iter().map(|arg| match arg {
            Arg::Text(text) => Component::text(text.as_str()).color(color(VALUE)),
            Arg::Message(message) => message.body().color(color(VALUE)),
        });
        Component::translatable(self.key)
            .args(args)
            .fallback(self.english())
            .color(color(self.color))
    }

    fn component(&self) -> Component {
        let muted = |text: &str| Component::text(text).color(color(MUTED));
        let mut text = self.body();
        if matches!(self.click.as_deref(), Some(ClickEvent::OpenUrl(_))) {
            text = text.color(color(ACCENT)).underlined();
        }
        let mut whole = Component::empty();
        match &self.lead {
            Some(lead) => {
                let lead = Component::text(lead.as_str()).color(color(VALUE));
                whole = whole.append(lead).append(muted(" - "));
            }
            None if self.line => whole = whole.append(muted(" \u{2022} ")),
            None => {
                let name = Component::text(NAME).color(color(ACCENT)).bold();
                whole = whole.append(name).append(muted(" \u{bb} "));
            }
        }
        whole = whole.append(text);
        if let Some(click) = &self.click {
            whole = whole.click(ClickEvent::clone(click));
        }
        if let Some(hover) = &self.hover {
            whole = whole.hover(HoverEvent::text(hover.body()));
        }
        whole
    }

    /// The English text, for the console.
    pub fn plain(&self) -> String {
        let text = self.english();
        let text = match &self.lead {
            Some(lead) => format!("{lead} - {text}"),
            None => text,
        };
        match self.click.as_deref() {
            Some(ClickEvent::OpenUrl(url)) if !text.contains(url.as_str()) => {
                format!("{text}: {url}")
            }
            _ => text,
        }
    }

    /// Sends it.
    pub fn send(&self, to: Sender) -> Result<()> {
        match to {
            Sender::Player(player) => Player::new(player).send(self.component()),
            _ => {
                soulshale_plugin::info!("{}", self.plain());
                Ok(())
            }
        }
    }
}

/// What a click on a command of the help types: up to the first argument, which is for the player
/// to fill in, and the first of several words to choose from.
fn typed(command: &str) -> String {
    let fixed = command.split(['<', '[']).next().unwrap_or("");
    match fixed.split_once('|') {
        Some((first, _)) => format!("{first} "),
        None => fixed.to_owned(),
    }
}

fn color(text: &str) -> TextColor {
    TextColor::parse(text).unwrap_or(TextColor::WHITE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_every_text_with_the_same_arguments() {
        let english: HashMap<String, String> = serde_json::from_str(ENGLISH).unwrap();
        for file in ["de.json"] {
            let path = format!("{}/lang/{file}", env!("CARGO_MANIFEST_DIR"));
            let other: HashMap<String, String> =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            for (key, text) in &english {
                let translated = other.get(key).unwrap_or_else(|| panic!("{file}: no {key}"));
                let count = |text: &str| text.matches("%s").count();
                assert_eq!(count(text), count(translated), "{file}: {key}");
            }
            assert_eq!(english.len(), other.len(), "{file}");
        }
    }

    #[test]
    fn every_key_in_the_code_exists_and_the_other_way_round() {
        // Every source file of the parts that talk to players.
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut folders = vec![source.join("plugin"), source.join("commands")];
        let mut code = String::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    code += &std::fs::read_to_string(path).unwrap();
                }
            }
        }
        let mut used: Vec<&str> = code
            .split('"')
            .filter(|part| part.starts_with("soulmap.") && part.len() > 10)
            .filter(|part| !part.contains([' ', '%']))
            .collect();
        used.sort_unstable();
        used.dedup();
        for key in &used {
            assert!(!english(key).is_empty(), "no text for {key}");
        }
        let texts: HashMap<String, String> = serde_json::from_str(ENGLISH).unwrap();
        for key in texts.keys() {
            assert!(used.contains(&key.as_str()), "{key} is not used");
        }
    }

    #[test]
    fn patterns_are_filled_as_minecraft_does() {
        let args = ["a".to_owned(), "50% b".to_owned()];
        assert_eq!(fill("%s and %s.", &args), "a and 50% b.");
        assert_eq!(fill("%s%% done, %s", &args), "a% done, 50% b");
        assert_eq!(fill("%s %s %s", &args), "a 50% b ");
        assert_eq!(fill("none", &args), "none");
    }

    #[test]
    fn a_click_types_a_command_the_server_knows() {
        assert_eq!(typed("/soulmap maps"), "/soulmap maps");
        assert_eq!(typed("/soulmap purge <map>"), "/soulmap purge ");
        assert_eq!(typed("/soulmap hide|show <player>"), "/soulmap hide ");
        assert_eq!(
            typed("/soulmap update [<map>|here <radius>]"),
            "/soulmap update "
        );
    }

    #[test]
    fn the_console_sees_addresses() {
        let text = message("soulmap.link").opens("http://x/#a").plain();
        assert_eq!(text, "Open the map at your position: http://x/#a");
        let text = message("soulmap.help.maps")
            .command("/soulmap maps")
            .plain();
        assert_eq!(text, "/soulmap maps - lists the maps");
    }
}
