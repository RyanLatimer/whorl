//! Line icons on a 16-point grid, all one stroke.

use rune::Icon;

macro_rules! icons {
    ($($name:ident = $d:literal;)*) => {
        $(pub static $name: Icon = Icon { name: stringify!($name), view: 16.0, body: concat!(
            r#"<path fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" d=""#, $d, r#""/>"#) };)*
    };
}

icons! {
    SIDEBAR = "M3.5 3h9A1.5 1.5 0 0 1 14 4.500v7a1.500 1.500 0 0 1-1.500 1.500h-9A1.500 1.500 0 0 1 2 11.500v-7A1.500 1.500 0 0 1 3.500 3zM6.500 3v10";
    BACK = "M9.500 4L5.500 8l4 4";
    ON = "M6.500 4l4 4-4 4";
    SEARCH = "M7 2.500a4.500 4.500 0 1 0 0 9 4.500 4.500 0 0 0 0-9zM10.300 10.300L13.500 13.500";
    FOLD = "M3 4h10M3 8h6M3 12h10";
    FULL = "M3 3.500h10M3 6.500h10M3 9.500h10M3 12.500h6";
    KEYS = "M6 6a2 2 0 1 1 2.800 1.800c-.5.25-.8.6-.8 1.200M8 11.500h.01M8 1.800a6.200 6.200 0 1 0 0 12.400A6.200 6.200 0 0 0 8 1.800z";
    PLUS = "M8 4v8M4 8h8";
    TRASH = "M3.500 5h9M6.500 5V3.500h3V5M5 5l.5 7.500h5L11 5";
    CLOSE = "M4.500 4.500l7 7M11.500 4.500l-7 7";
    DAY = "M3.500 3.500h9v9h-9zM3.500 6.500h9M6 2v2.500M10 2v2.500";
    NOTE = "M4 2.500h5.500L12 5v8.500H4zM6.500 7h3M6.500 10h3";
    THOUGHT = "M2.500 4.500h3.500M6 4.500v6h3.500M6 4.500h3.500M9.500 3h4v3h-4zM9.500 9h4v3h-4z";
    RENAME = "M3 13l.6-2.800L10.800 3l2.200 2.200-7.200 7.200L3 13zM9.300 4.500l2.200 2.200";
    COPY = "M6 5.500h7.500V13.500H6zM10.500 5.500V2.500H2.500v8H6";
    FOLDER = "M2 4.500A1 1 0 0 1 3 3.500h3l1.500 1.500H13a1 1 0 0 1 1 1V11.500a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1z";
    ALONE = "M2.500 8h11";
    BRANCHED = "M2.500 8h11M6 8V4.500A1 1 0 0 1 7 3.500h6.500M6 8v3.500a1 1 0 0 0 1 1h6.500";
    NEW_FOLDER = "M2 4.500A1 1 0 0 1 3 3.500h3l1.500 1.500H13a1 1 0 0 1 1 1V11.500a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1zM8 7v3.500M6.250 8.750h3.500";
    OPEN = "M4 6.500l4 4 4-4";
    CHOOSE = "M5 6.500l3-3 3 3M5 9.500l3 3 3-3";
    CHECK = "M3.500 8.500l3 3 6-7";
    VAULT = "M3 4.500h10v8H3zM5 2.500h6M6.500 8h3";
    MINUS = "M4 8h8";
    SIZE = "M1.500 12.500L5 4l3.500 8.500M2.700 9.500h4.600M10 12.500l2.250-5.500 2.250 5.500M10.800 10.700h2.900";
    RUN = "M5 4l4 4-4 4M10 12h3";
}
