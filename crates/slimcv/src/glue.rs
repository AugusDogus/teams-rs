//! What the official client's loader script says of the module it loads.
//!
//! The module is an Emscripten build: its imports and exports are named by
//! single letters that change with every build, and the script beside it
//! (also Emscripten's, minified) is what knows which letter is which. So
//! the letters are read from that script, each import's function found by
//! what its body does rather than by its name, the way a patch finds a
//! method in an app it was not written against: by fingerprint.

use std::collections::HashMap;

use anyhow::{bail, Context as _, Result};

/// The loader script, as far as the module's host needs it.
pub struct Glue {
    /// Each import's letter and the body of the function behind it.
    imports: HashMap<String, String>,
    /// The export run first: the module's static constructors.
    pub ctors: String,
    /// The export that is its `main`.
    pub main: String,
}

/// What an import does, as far as the host must do it too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Import {
    /// A C++ class is being bound: its type and name.
    RegisterClass,
    /// A bound class's constructor: how to call it.
    ClassConstructor,
    /// A bound class's method: its name and how to call it.
    ClassFunction,
    /// JavaScript written inline in the C++: the module handing a frame's
    /// result back.
    InlineScript,
    /// Milliseconds since the module started.
    Now,
    /// A clock's time in nanoseconds.
    ClockTime,
    /// Bytes for the standard output: the module's log.
    Write,
    /// Random bytes.
    Entropy,
    /// The size of the environment: none.
    EnvironSizes,
    Abort,
    /// Nothing to do but answer with this (a refusal's error number, or
    /// nothing at all).
    Answer(i32),
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

/// The object the module is instantiated with: `{j:eC,x:eE,...}`, a
/// single letter to a function's name, a score or more of them.
fn import_object(js: &str) -> Option<Vec<(String, String)>> {
    let bytes = js.as_bytes();
    let mut at = 0;
    while let Some(open) = js[at..].find('{').map(|i| i + at) {
        at = open + 1;
        let mut pairs = Vec::new();
        let mut i = open + 1;
        loop {
            // A letter, a colon, a name.
            if i + 2 >= bytes.len() || !bytes[i].is_ascii_alphanumeric() || bytes[i + 1] != b':' {
                break;
            }
            let key = &js[i..i + 1];
            let start = i + 2;
            let mut end = start;
            while end < bytes.len() && is_ident(bytes[end]) {
                end += 1;
            }
            if end == start {
                break;
            }
            pairs.push((key.to_string(), js[start..end].to_string()));
            match bytes.get(end) {
                Some(b',') => i = end + 1,
                Some(b'}') if pairs.len() >= 20 => return Some(pairs),
                _ => break,
            }
        }
    }
    None
}

/// The body of `name=function(...){...}`, braces matched (strings skipped).
fn function_body<'a>(js: &'a str, name: &str) -> Option<&'a str> {
    let bytes = js.as_bytes();
    let needle = format!("{name}=function(");
    let mut at = 0;
    while let Some(found) = js[at..].find(&needle).map(|i| i + at) {
        at = found + needle.len();
        if found > 0 && is_ident(bytes[found - 1]) {
            continue;
        }
        let open = js[at..].find('{').map(|i| i + at)?;
        let (mut depth, mut i) = (0usize, open);
        while i < bytes.len() {
            match bytes[i] {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&js[found..=i]);
                    }
                }
                quote @ (b'"' | b'\'' | b'`') => {
                    i += 1;
                    while i < bytes.len() && bytes[i] != quote {
                        i += if bytes[i] == b'\\' { 2 } else { 1 };
                    }
                }
                _ => {}
            }
            i += 1;
        }
        return None;
    }
    None
}

impl Glue {
    pub fn parse(js: &str) -> Result<Self> {
        let pairs = import_object(js).context("the loader script has no import table (a letter to a function, a score of them)")?;
        let mut imports = HashMap::new();
        for (letter, name) in pairs {
            let body = function_body(js, &name).with_context(|| format!("the loader script's import {letter} ({name}) has no function"))?;
            imports.insert(letter, body.to_string());
        }
        // `r._main=rT.J`: the exports' variable, and main's letter.
        let main_at = js.find("._main=").context("the loader script names no main")? + "._main=".len();
        let rest = &js[main_at..];
        let dot = rest.find('.').filter(|dot| *dot > 0 && rest.as_bytes()[..*dot].iter().all(|c| is_ident(*c))).context("the loader script's main is not an export")?;
        let exports = &rest[..dot];
        let main = rest[dot + 1..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>();
        // `rT.G()`: the one export called outright, with nothing, as the
        // runtime starts.
        let call = format!("{exports}.");
        let ctors = js
            .match_indices(&call)
            .filter(|(i, _)| *i == 0 || !is_ident(js.as_bytes()[i - 1]))
            .find_map(|(i, _)| {
                let rest = &js[i + call.len()..];
                let letter: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                (!letter.is_empty() && rest[letter.len()..].starts_with("()")).then_some(letter)
            })
            .context("the loader script never runs the module's constructors")?;
        anyhow::ensure!(!main.is_empty(), "the loader script's main has no export");
        Ok(Self { imports, ctors, main })
    }

    /// What the import `letter` does. `signature` is its type as the
    /// module declares it (`iii>i`: three 32-bit integers in, one out; `j`
    /// 64-bit, `d` a double), which settles most; what the function's body
    /// mentions settles the rest.
    pub fn import(&self, letter: &str, signature: &str) -> Result<Import> {
        let body = self.imports.get(letter).with_context(|| format!("the loader script gives the module no import {letter}"))?;
        let has = |token: &str| body.contains(token);
        Ok(match signature {
            "iiiiiiiiiiiii>" => Import::RegisterClass,
            "iiiiiiiiii>" if has("pureVirtualFunctions") => Import::ClassFunction,
            "iiiiii>" if has("constructor_body") => Import::ClassConstructor,
            ">d" => Import::Now,
            "iji>i" => Import::ClockTime,
            ">" => Import::Abort,
            // Seeking in a file there is none of.
            "ijii>i" => Import::Answer(70),
            "iiii>i" if has("+=8") => Import::Write,
            // Opening a file gives descriptor 0, as the script's own does
            // (it answers nothing); reading from it is refused.
            "iiii>i" if has("varargs") => Import::Answer(0),
            "iiii>i" => Import::Answer(52),
            "iii>i" if has("varargs") => Import::Answer(0),
            "iii>i" => Import::InlineScript,
            "ii>i" if has("subarray") => Import::Entropy,
            "ii>i" if has("4*") => Import::Answer(0),
            "ii>i" => Import::EnvironSizes,
            // Closing a file (refused), or growing the memory (refused,
            // which is 0: the script's own never grows it).
            "i>i" if has("52") => Import::Answer(52),
            "i>i" => Import::Answer(0),
            // The rest bind types the host passes as they are (numbers,
            // strings, views) or sets the time zone: nothing to do.
            other if other.ends_with('>') => Import::Answer(0),
            other => bail!("the module's import {letter} has a type the host doesn't know: {other}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A loader in the shape Emscripten's minified one has.
    const LOADER: &str = concat!(
        "var q={x:1},tA=function(e,t,r,n,o,i,a,s,u,c){s&&e.registeredClass.pureVirtualFunctions.push(t)},",
        "tQ=function(e,t,r,n,o,i,a,s,u,c){eP[e].fields.push({fieldName:eB(t)})},",
        "rt=function(e,t,r){return re(e,t,r)},eC=function(e,t,r){return eS.varargs=r,0},",
        "rp=function(e,t,r,n){for(var o=0,i=0;i<r;i++){var a=I[t>>2];t+=8;o+=a}return I[n>>2]=o,0},",
        "rl=function(e,t,r,n){return 52},eT=function(e,t,r,n){eS.varargs=n},",
        "rv=function(e,t){return rg(O.subarray(e,e+t)),0},rs=function(e,t){I[e+4*0>>2]=t;return 0},",
        "ru=function(e,t){I[e>>2]=0;I[t>>2]=0;return 0},rc=function(e){return 52},rr=function(e){return O.length,!1},",
        "tk=function(e,t,r,n,o,i){e.registeredClass.constructor_body=[]},tZ=function(e,t,r,n,o,i){eP[e]={rawDestructor:1}},",
        "ek=function(){return X(\"}\")},t2=function(){return performance.now()},",
        "rE={c:tA,B:tQ,k:rt,j:eC,i:rp,v:rl,y:eT,n:rv,q:rs,r:ru,h:rc,t:rr,A:tk,C:tZ,z:ek,g:t2,a:tA,b:tA,d:tA,e:tA,f:tA,l:tA,m:tA},",
        "go=function(){rT=e.exports;U=function(){D(),rT.G()};rk=rT.H,rP=r._main=rT.J,rA=rT.K}"
    );

    #[test]
    fn the_loader_says_which_letter_is_which() {
        let glue = Glue::parse(LOADER).expect("the loader parses");
        assert_eq!((glue.ctors.as_str(), glue.main.as_str()), ("G", "J"));
        let import = |letter: &str, signature: &str| glue.import(letter, signature).expect("a known import");
        assert_eq!(import("c", "iiiiiiiiii>"), Import::ClassFunction);
        // The same type, another body: a field of a bound struct, which
        // the host has nothing to do for.
        assert_eq!(import("B", "iiiiiiiiii>"), Import::Answer(0));
        assert_eq!(import("A", "iiiiii>"), Import::ClassConstructor);
        assert_eq!(import("C", "iiiiii>"), Import::Answer(0));
        assert_eq!(import("k", "iii>i"), Import::InlineScript);
        assert_eq!(import("j", "iii>i"), Import::Answer(0));
        assert_eq!(import("i", "iiii>i"), Import::Write);
        assert_eq!(import("v", "iiii>i"), Import::Answer(52));
        assert_eq!(import("y", "iiii>i"), Import::Answer(0));
        assert_eq!(import("n", "ii>i"), Import::Entropy);
        assert_eq!(import("q", "ii>i"), Import::Answer(0));
        assert_eq!(import("r", "ii>i"), Import::EnvironSizes);
        assert_eq!(import("h", "i>i"), Import::Answer(52));
        assert_eq!(import("t", "i>i"), Import::Answer(0));
        assert_eq!(import("z", ">"), Import::Abort);
        assert_eq!(import("g", ">d"), Import::Now);
        assert!(glue.import("Z", ">").is_err());
    }

    #[test]
    fn a_function_ends_at_its_own_brace() {
        let js = "a=1,eG=function(e){var s=\"}\";if(e){return{a:1}}return 2},eH=function(){}";
        assert_eq!(function_body(js, "eG"), Some("eG=function(e){var s=\"}\";if(e){return{a:1}}return 2}"));
        // Not the tail of a longer name.
        assert_eq!(function_body("xeG=function(){}", "eG"), None);
    }
}
