use crate::apps::{Apartment, App};
use std::collections::HashSet;
use std::path::Path;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSIDFromProgID, CoCreateInstance, DISPATCH_FLAGS, DISPATCH_METHOD,
    DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT, DISPPARAMS, EXCEPINFO, IDispatch,
};
use windows::Win32::System::Ole::DISPID_PROPERTYPUT;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, GUID, PCWSTR, Result, w};

const CONNECTION: &str = "Provider=Search.CollatorDSO;Extended Properties=\"Application=Windows\";";

#[derive(Default)]
pub struct Search {
    query: Option<String>,
    generation: u64,
    in_flight: bool,
    due: bool,
    pub results: Results,
}

#[derive(Default)]
pub enum Results {
    #[default]
    Idle,
    Pending,
    Ready(Vec<App>),
    Unavailable,
}

impl Search {
    pub fn set_query(&mut self, query: Option<&str>) -> bool {
        if self.query.as_deref() == query {
            return false;
        }
        self.query = query.map(str::to_owned);
        self.generation = self.generation.wrapping_add(1);
        self.due = false;
        self.results = if query.is_some() {
            Results::Pending
        } else {
            Results::Idle
        };
        true
    }

    pub fn debounce_elapsed(&mut self) {
        self.due = self.query.is_some();
    }

    pub fn take_request(&mut self) -> Option<(u64, String)> {
        if self.in_flight || !self.due {
            return None;
        }
        let query = self.query.clone()?;
        self.due = false;
        self.in_flight = true;
        Some((self.generation, query))
    }

    pub fn complete(&mut self, generation: u64, results: Result<Vec<App>>) -> bool {
        self.in_flight = false;
        if self.generation != generation {
            return false;
        }
        self.results = match results {
            Ok(hits) => Results::Ready(hits),
            Err(_) => Results::Unavailable,
        };
        true
    }
}

pub fn scope(raw: &str) -> (&str, bool) {
    let raw = raw.trim();
    if raw
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("files:"))
    {
        (raw[6..].trim(), true)
    } else {
        (raw, false)
    }
}

pub fn can_search(query: &str) -> bool {
    query.chars().take(2).count() == 2
        && query.chars().any(char::is_alphanumeric)
        && !query.chars().any(char::is_control)
        && !Path::new(query.trim_matches('"')).is_absolute()
}

pub fn find(query: &str) -> Result<Vec<App>> {
    let _apartment = Apartment::enter()?;
    let connection: IDispatch = unsafe {
        let clsid = CLSIDFromProgID(w!("ADODB.Connection"))?;
        CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER)?
    };
    invoke(
        &connection,
        w!("ConnectionTimeout"),
        DISPATCH_PROPERTYPUT,
        &mut [3i32.into()],
    )?;
    invoke(
        &connection,
        w!("CommandTimeout"),
        DISPATCH_PROPERTYPUT,
        &mut [3i32.into()],
    )?;
    invoke(
        &connection,
        w!("Open"),
        DISPATCH_METHOD,
        &mut [CONNECTION.into()],
    )?;
    let results = read_rows(&connection, &sql(query));
    let _ = invoke(&connection, w!("Close"), DISPATCH_METHOD, &mut []);
    results
}

fn sql(query: &str) -> String {
    let literal = query.replace('\'', "''");
    // Prefix terms use the full-text index. A leading wildcard on the whole
    // filename can force Windows Search to scan the catalog for every query.
    let names = query
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .take(12)
        .map(|term| format!("\"{term}*\""))
        .collect::<Vec<_>>()
        .join(" AND ");
    let predicate =
        format!("System.FileName = '{literal}' OR CONTAINS(System.FileName, '{names}')");
    let predicate = if query
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .take(3)
        .count()
        == 3
    {
        format!("{predicate} OR FREETEXT(System.Search.Contents, '{literal}')")
    } else {
        predicate
    };
    format!(
        "SELECT TOP 36 System.ItemPathDisplay, System.Search.Rank FROM SYSTEMINDEX \
         WHERE SCOPE='file:' AND System.ItemType <> 'Directory' \
         AND System.ItemType <> '.lnk' AND System.ItemType <> '.exe' AND System.ItemType <> '.url' \
         AND ({predicate}) ORDER BY System.Search.Rank DESC, System.DateModified DESC"
    )
}

fn read_rows(connection: &IDispatch, sql: &str) -> Result<Vec<App>> {
    let rows = IDispatch::try_from(&invoke(
        connection,
        w!("Execute"),
        DISPATCH_METHOD,
        &mut [sql.into()],
    )?)?;
    let fields = IDispatch::try_from(&invoke(&rows, w!("Fields"), DISPATCH_PROPERTYGET, &mut [])?)?;
    let path_field = IDispatch::try_from(&invoke(
        &fields,
        w!("Item"),
        DISPATCH_PROPERTYGET,
        &mut [0i32.into()],
    )?)?;
    let mut hits = Vec::new();
    let mut seen = HashSet::new();
    while !bool::try_from(&invoke(&rows, w!("EOF"), DISPATCH_PROPERTYGET, &mut [])?)? {
        let value = invoke(&path_field, w!("Value"), DISPATCH_PROPERTYGET, &mut [])?;
        if let Ok(path) = BSTR::try_from(&value)
            && let Some(app) = App::parse_path(&path.to_string())
            && !app.is_app()
            && seen.insert(app.key())
        {
            hits.push(app);
        }
        invoke(&rows, w!("MoveNext"), DISPATCH_METHOD, &mut [])?;
    }
    let _ = invoke(&rows, w!("Close"), DISPATCH_METHOD, &mut []);
    Ok(hits)
}

fn invoke(
    object: &IDispatch,
    name: PCWSTR,
    mode: DISPATCH_FLAGS,
    args: &mut [VARIANT],
) -> Result<VARIANT> {
    let iid = GUID::zeroed();
    let mut member = 0;
    let mut property_put = DISPID_PROPERTYPUT;
    let arguments = DISPPARAMS {
        rgvarg: if args.is_empty() {
            std::ptr::null_mut()
        } else {
            args.as_mut_ptr()
        },
        cArgs: args.len() as u32,
        rgdispidNamedArgs: if mode == DISPATCH_PROPERTYPUT {
            &mut property_put
        } else {
            std::ptr::null_mut()
        },
        cNamedArgs: u32::from(mode == DISPATCH_PROPERTYPUT),
    };
    let mut result = VARIANT::default();
    let mut exception = EXCEPINFO::default();
    // The parameters and result live through Invoke. Each call here has at most one positional argument.
    unsafe {
        object.GetIDsOfNames(&iid, &name, 1, 0, &mut member)?;
        let call = object.Invoke(
            member,
            &iid,
            0,
            mode,
            &arguments,
            Some(&mut result),
            Some(&mut exception),
            None,
        );
        if let Some(fill) = exception.pfnDeferredFillIn {
            let _ = fill(&mut exception);
        }
        let description = std::mem::ManuallyDrop::take(&mut exception.bstrDescription);
        std::mem::ManuallyDrop::drop(&mut exception.bstrSource);
        std::mem::ManuallyDrop::drop(&mut exception.bstrHelpFile);
        call.map_err(|error| {
            windows::core::Error::new(
                error.code(),
                format!("{}: {}", name.to_string().unwrap_or_default(), description),
            )
        })?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_obsolete_file_query_cannot_replace_new_results() {
        let mut search = Search::default();
        search.set_query(Some("draft"));
        search.debounce_elapsed();
        let (old, _) = search.take_request().unwrap();
        search.set_query(Some("invoice"));
        search.debounce_elapsed();
        assert!(search.take_request().is_none());
        assert!(!search.complete(old, Ok(Vec::new())));
        let (current, query) = search.take_request().unwrap();
        assert_eq!(query, "invoice");
        assert!(search.complete(current, Ok(Vec::new())));
        assert!(matches!(search.results, Results::Ready(_)));
    }

    #[test]
    fn scope_strips_files_prefix_case_insensitively() {
        assert_eq!(scope("files: report"), ("report", true));
        assert_eq!(scope("  FILES:   Budget 2026 "), ("Budget 2026", true));
        assert_eq!(scope("files:"), ("", true));
        assert_eq!(scope("  notes  "), ("notes", false));
    }

    #[test]
    fn can_search_validates_query_shape() {
        assert!(!can_search(""));
        assert!(!can_search("a"));
        assert!(!can_search("--"));
        assert!(!can_search("ab\ncd"));
        assert!(!can_search(r"C:\Users\me\report.pdf"));
        assert!(!can_search(r#""C:\Users\me\report.pdf""#));
        assert!(can_search("ab"));
        assert!(can_search("Q4 budget"));
    }

    #[test]
    fn sql_enforces_top_limit_term_cap_escaping_and_freetext_threshold() {
        let short = sql("ab");
        assert!(short.starts_with("SELECT TOP 36 "));
        assert!(short.contains("System.FileName = 'ab'"));
        assert!(short.contains(r#"CONTAINS(System.FileName, '"ab*"')"#));
        assert!(!short.contains("FREETEXT"));
        assert!(short.ends_with("ORDER BY System.Search.Rank DESC, System.DateModified DESC"));

        let quoted = sql("year's draft");
        assert!(quoted.contains("System.FileName = 'year''s draft'"));
        assert!(quoted.contains("OR FREETEXT(System.Search.Contents, 'year''s draft')"));

        let many = sql("t1 t2 t3 t4 t5 t6 t7 t8 t9 t10 t11 t12 t13 t14");
        assert!(many.contains(r#""t12*""#));
        assert!(!many.contains(r#""t13*""#));
    }

    #[test]
    #[ignore = "requires the Windows Search service and its local index"]
    fn connects_to_the_local_windows_index() {
        let matches = find("desktop").expect("native Windows index accepts the query");
        assert!(
            !matches.is_empty(),
            "requires at least one indexed match for desktop"
        );
        find("year's 50% [draft]").expect("literal punctuation remains a valid search");
    }
}
