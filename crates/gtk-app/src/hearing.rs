//! "Adjust to my hearing", for the output in use: its page under Listen, the
//! test's dialog and procedure, the graph of each ear and the row that opens
//! the page from an output's settings.
mod graph;
mod page;
mod row;
mod test;

pub(crate) use page::HearingPage;
pub(crate) use row::HearingRow;
pub(crate) use test::HearingTest;
