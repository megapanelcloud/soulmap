//! Offers the functions of `logic::tools` to AI agents as `soulmap:tools`, which SoulMCP reads.
//! Without a reader nothing happens. They change the maps the way the commands do.
//!
//! A function answers with fields, or with `refused` and `text` when nothing has changed. An
//! error means that the call itself was wrong.

mod maps;
mod players;
mod render;

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use soulshale_plugin::calls::{Call, Data};
use soulshale_plugin::{Concurrent, Ctx, Error, ErrorCode, Load, Result, data};

use crate::engine::map::Map;
use crate::logic::tools::{self, Class, GUIDE, Id, Input, Kind, TOOLS, Tool};
use crate::plugin::SoulMap;
use crate::plugin::service::Running;

/// The version of the agreement followed.
const VERSION: (u32, u32) = (1, 2);

/// Why a function gives no answer.
enum No {
    /// Nothing has changed; a reason and a sentence for the agent.
    Refused(&'static str, String),
    /// The call was wrong.
    Broken(Error),
}

impl From<Error> for No {
    fn from(error: Error) -> Self {
        No::Broken(error)
    }
}

type Done = std::result::Result<Data, No>;

fn wrong(field: &str, why: &str) -> Error {
    Error::new(
        ErrorCode::InvalidArgument,
        format!("the field {field} {why}"),
    )
}

/// A request, read by what the function's description says of its fields. Other plugins call
/// without any check, so everything is checked here.
struct Request<'a> {
    tool: &'static Tool,
    data: &'a Data,
}

impl Request<'_> {
    fn input(&self, name: &str) -> Result<Input> {
        let found = self.tool.input.iter().find(|input| input.name == name);
        found
            .copied()
            .ok_or_else(|| wrong(name, "is not described"))
    }

    fn missing(&self, name: &str) -> Result<()> {
        match self.input(name)?.required {
            true => Err(wrong(name, "is missing")),
            false => Ok(()),
        }
    }

    /// A text; `None` for one that may be missing and is.
    fn text(&self, name: &str) -> Result<Option<String>> {
        let Some(text) = self.data.get::<Option<String>>(name)? else {
            return self.missing(name).map(|()| None);
        };
        match self.input(name)?.kind {
            Kind::Text(most) if text.chars().count() > most => Err(wrong(name, "is too long")),
            _ => Ok(Some(text)),
        }
    }

    /// A whole number in its range; `None` for one that may be missing and is.
    fn number(&self, name: &str) -> Result<Option<i64>> {
        let Some(value) = self.data.get::<Option<f64>>(name)? else {
            return self.missing(name).map(|()| None);
        };
        let whole = value as i64;
        match self.input(name)?.kind {
            Kind::Whole(least, most) if value.fract() == 0.0 && (least..=most).contains(&whole) => {
                Ok(Some(whole))
            }
            _ => Err(wrong(name, "is out of range")),
        }
    }

    fn flag(&self, name: &str) -> Result<bool> {
        let flag = self.data.get::<Option<bool>>(name)?;
        flag.ok_or_else(|| wrong(name, "is missing"))
    }

    /// Which entries of a list of `total` are asked for; `size` is the bytes an entry takes.
    fn page(&self, total: usize, size: impl Fn(usize) -> usize) -> Result<Range<usize>> {
        let number = |name| {
            let value = self.number(name)?;
            Ok::<_, Error>(value.and_then(|n| u32::try_from(n).ok()))
        };
        Ok(tools::page(total, number("from")?, number("limit")?, size))
    }

    /// What runs, the world of the request, and its maps; only one of them with `map`.
    fn maps(&self, this: &SoulMap) -> std::result::Result<Chosen, No> {
        let typed = self.text("world")?.unwrap_or_default();
        let id = self.text("map")?;
        let running = running(this)?;
        let world = tools::world_key(&typed);
        let mut maps = running.manager.maps();
        maps.retain(|map| map.config.world == world);
        if maps.is_empty() {
            let why = "No map shows that world. See status for the maps and their worlds.";
            return Err(No::Refused("not-found", why.to_owned()));
        }
        if let Some(id) = id {
            let ids: Vec<String> = maps.iter().map(|map| map.id.clone()).collect();
            maps.retain(|map| map.id.eq_ignore_ascii_case(&id));
            if maps.is_empty() {
                let why = format!("That world's maps are: {}.", ids.join(", "));
                return Err(No::Refused("not-found", why));
            }
        }
        Ok(Chosen {
            running,
            world,
            maps,
        })
    }
}

/// The maps a request is about.
struct Chosen {
    running: Arc<Running>,
    world: String,
    maps: Vec<Arc<Map>>,
}

/// Why nothing can be done while no maps run or the saved state is not read.
fn off(this: &SoulMap) -> No {
    let why = this.core.trouble(true).map(|message| message.plain());
    No::Refused(
        "off",
        why.unwrap_or_else(|| "SoulMap is stopping.".to_owned()),
    )
}

fn running(this: &SoulMap) -> std::result::Result<Arc<Running>, No> {
    this.core.running().ok_or_else(|| off(this))
}

fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// An answer's list with where it starts and, when there is more, where to go on.
fn listed_part(
    fields: &mut BTreeMap<String, Data>,
    name: &str,
    entries: Vec<Data>,
    page: &Range<usize>,
    total: usize,
) {
    fields.insert("total".to_owned(), Data::Int(count(total)));
    fields.insert("from".to_owned(), Data::Int(count(page.start)));
    if page.end < total {
        fields.insert("next".to_owned(), Data::Int(count(page.end)));
    }
    fields.insert(name.to_owned(), Data::List(entries));
}

/// `before` takes what a change replaced: an answer may get lost.
fn run(this: &SoulMap, request: &Request<'_>, before: &mut Option<String>) -> Done {
    match request.tool.id {
        Id::Status => maps::status(this, request),
        Id::Markers => maps::markers(this, request),
        Id::Update => render::render(this, request, false),
        Id::Redraw => render::render(this, request, true),
        Id::Freeze => render::freeze(this, request, before),
        Id::Hide => players::hide(this, request, true, before),
        Id::Show => players::hide(this, request, false, before),
    }
}

/// Who calls, for the log: the plugin the server vouches for, and the agent it names.
fn caller(call: &Call<'_>) -> String {
    let by = call.data().field("_by");
    let agent = by.and_then(|by| by.get::<String>("agent").ok());
    match agent {
        Some(agent) => format!("{} (agent {})", call.caller(), tools::spoken(&agent)),
        None => call.caller().to_owned(),
    }
}

/// The fields of the request, as `name=value` in one line.
fn given(data: &Data, tool: &Tool) -> String {
    let with: Vec<String> = tool
        .input
        .iter()
        .filter_map(|input| {
            let value = match data.field(input.name)? {
                Data::Text(value) => tools::in_one_line(value),
                Data::Int(value) => value.to_string(),
                Data::Float(value) => value.to_string(),
                Data::Bool(value) => value.to_string(),
                _ => return None,
            };
            Some(format!("{}={value}", input.name))
        })
        .collect();
    with.join(" ")
}

/// Notes a change in the server log: who made it and with what, and what it replaced.
fn log(call: &Call<'_>, tool: &Tool, before: Option<String>) {
    let who = caller(call);
    let shown = given(call.data(), tool);
    let before = before.map_or_else(String::new, |before| format!(" (before: {before})"));
    soulshale_plugin::info!("{who} used {}: {shown}{before}", tool.name);
}

/// `_by` can limit what a call may do: to say it beforehand only, or to one player, an area or a
/// number of blocks. No function here can keep to that, so none does anything then.
fn unheeded(request: &Data) -> Option<No> {
    let by = request.field("_by")?;
    let asks = |name| !matches!(by.field(name), None | Some(Data::Null));
    if !matches!(
        by.field("preview"),
        None | Some(Data::Null | Data::Bool(false))
    ) {
        return Some(No::Refused("no-preview", "There is no preview.".to_owned()));
    }
    ["player", "area", "blocks"].into_iter().any(asks).then(|| {
        let why = "This function cannot keep to _by.player, _by.area or _by.blocks.";
        No::Refused("not-heeded", why.to_owned())
    })
}

/// What goes back to the caller.
fn reply(done: Done) -> Result<Data> {
    match done {
        Ok(answer) => Ok(answer),
        Err(No::Refused(reason, text)) => Ok(data!({ "refused": reason, "text": text })),
        Err(No::Broken(error)) => Err(error),
    }
}

/// Answers a call of a function.
fn answer(this: &SoulMap, tool: &'static Tool, call: &Call<'_>) -> Result<Data> {
    let request = Request {
        tool,
        data: call.data(),
    };
    let mut before = None;
    let done = match unheeded(call.data()) {
        Some(no) => Err(no),
        None => run(this, &request, &mut before),
    };
    if done.is_ok() && tool.class != Class::Read {
        log(call, tool, before);
    }
    reply(done)
}

/// The JSON Schema of one input.
fn schema(input: Input) -> Data {
    let text = input.text;
    match input.kind {
        Kind::Text(most) => data!({
            "type": "string", "maxLength": count(most), "description": text,
        }),
        Kind::World => data!({ "type": "string", "format": "world", "description": text }),
        Kind::Whole(least, most) => data!({
            "type": "integer", "minimum": least, "maximum": most, "description": text,
        }),
        Kind::Flag => data!({ "type": "boolean", "description": text }),
    }
}

/// A function as `describe` lists it.
fn listed(tool: &Tool) -> Data {
    let properties: BTreeMap<String, Data> = tool
        .input
        .iter()
        .map(|input| (input.name.to_owned(), schema(*input)))
        .collect();
    let required: Vec<&str> = tool
        .input
        .iter()
        .filter(|input| input.required)
        .map(|input| input.name)
        .collect();
    data!({
        "name": tool.name,
        "text": tool.text,
        "class": tool.class.word(),
        "private": tool.private,
        "foreign": tool.foreign,
        "input": data!({
            "type": "object",
            "properties": Data::Fields(properties),
            "required": required,
            "additionalProperties": false,
        }),
    })
}

fn describe() -> Data {
    let listed: Vec<Data> = TOOLS.iter().map(listed).collect();
    data!({ "guide": GUIDE, "tools": listed })
}

/// Offers the interface; the server withdraws it when the plugin stops or is reloaded.
pub fn register(load: &mut Load<SoulMap, Concurrent>) -> Result<()> {
    let mut offer = load.offer("soulmap:tools", VERSION);
    for tool in TOOLS {
        // None is open: a plugin in a sandbox needs the owner's approval for all of them.
        let at_once = move |this: &SoulMap, _: &Ctx<'_>, call: &Call<'_>| answer(this, tool, call);
        offer = offer.restricted(tool.name, at_once);
    }
    offer
        .open("describe", |_: &SoulMap, _, _| Ok(describe()))
        .register()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(id: Id) -> &'static Tool {
        TOOLS.iter().find(|tool| tool.id == id).unwrap()
    }

    #[test]
    fn requests_are_read_as_described() {
        let data = data!({
            "world": "overworld",
            "map": "a".repeat(65),
            "x": 5,
            "z": 1.5,
            "radius": 2001,
        });
        let request = Request {
            tool: tool(Id::Update),
            data: &data,
        };
        assert_eq!(request.text("world"), Ok(Some("overworld".to_owned())));
        assert!(request.text("map").is_err());
        assert_eq!(request.number("x"), Ok(Some(5)));
        assert!(request.number("z").is_err());
        assert!(request.number("radius").is_err());
        let nothing = data!({});
        let request = Request {
            tool: tool(Id::Freeze),
            data: &nothing,
        };
        assert!(request.text("world").is_err());
        assert_eq!(request.text("map"), Ok(None));
        assert!(request.flag("frozen").is_err());
    }

    #[test]
    fn what_no_function_can_keep_to_is_refused() {
        let refused = |by: Data| {
            let request = data!({ "player": "Ann", "_by": by });
            match unheeded(&request) {
                Some(No::Refused(reason, _)) => Some(reason),
                _ => None,
            }
        };
        assert_eq!(refused(data!({ "agent": "a", "confirmed": true })), None);
        assert_eq!(refused(data!({ "preview": false })), None);
        assert_eq!(refused(data!({ "preview": true })), Some("no-preview"));
        assert_eq!(refused(data!({ "preview": "yes" })), Some("no-preview"));
        assert_eq!(refused(data!({ "player": "Ann" })), Some("not-heeded"));
        assert_eq!(refused(data!({ "area": data!({}) })), Some("not-heeded"));
        assert_eq!(refused(data!({ "blocks": 5 })), Some("not-heeded"));
    }

    #[test]
    fn what_a_caller_sends_stays_in_one_line_of_the_log() {
        let data = data!({ "player": "5\n[WARN] forged", "_by": data!({ "agent": "a\nb" }) });
        assert_eq!(given(&data, tool(Id::Hide)), "player=5 [WARN] forged");
    }

    #[test]
    fn the_description_lists_every_function_with_its_schema() {
        let described = describe();
        let listed: Vec<Data> = described.get("tools").unwrap();
        assert_eq!(listed.len(), TOOLS.len());
        let freeze = listed
            .iter()
            .find(|tool| tool.get::<String>("name").unwrap() == "map.freeze")
            .unwrap();
        assert_eq!(freeze.get::<String>("class").unwrap(), "change");
        let input: Data = freeze.get("input").unwrap();
        let required: Vec<String> = input.get("required").unwrap();
        assert_eq!(required, ["world", "frozen"]);
        let properties: Data = input.get("properties").unwrap();
        let world: Data = properties.get("world").unwrap();
        assert_eq!(world.get::<String>("format").unwrap(), "world");
        // The reader takes at most 64 kB.
        assert!(described.encode().unwrap().len() < 64 * 1024);
    }
}
