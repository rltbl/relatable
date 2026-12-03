use crate::{
    self as rltbl,
    column::Column,
    core::{ColumnID, Relatable, RowID},
    result_set::ResultSet,
    select::Select,
    user::Cursor,
};
use rltbl::user::{Account, UserCursor};

use anyhow::Result;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Site {
    pub title: String,
    pub root: String,
    pub editable: bool,
    pub undoable: bool,
    pub redoable: bool,
    pub user: Account,
    pub users: IndexMap<String, UserCursor>,
    pub tables: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Page {
    pub path: String,
    pub formats: IndexMap<String, String>,
    pub editable: bool,
    pub tableset: String,
    pub tab_groups: Vec<Tab>,
    pub tabs: Vec<Tab>,
    pub selection: (ColumnID, RowID),
}

impl Default for Page {
    fn default() -> Self {
        Self {
            path: Default::default(),
            formats: Default::default(),
            editable: true,
            tableset: Default::default(),
            tab_groups: Default::default(),
            tabs: Default::default(),
            selection: (-1, -1),
        }
    }
}

impl Page {
    /// Find the grid coordinates of a Selection.
    /// We use the ResultSet for its Select and columns.
    pub async fn find_selection(
        rltbl: &Relatable,
        result_set: &ResultSet,
        selection: &Selection,
    ) -> Result<(ColumnID, RowID)> {
        let row_id = selection.row_id();

        let x = selection.column_index(&result_set.columns);

        let mut select = Select::from(&result_set.select.table_name);
        if select.view_name.is_empty() {
            select.view_name = format!("{}_union", select.table_name);
        }
        select.where_eq("_id", row_id)?;
        let (sql, params) = select
            .to_sql(&rltbl.pool.syntax().name())
            .unwrap_or_default();
        if rltbl.pool.query(&sql, params).await?.rows.is_empty() {
            return Ok((x, -1));
        }

        let mut select = result_set.select.clone();
        if select.view_name.is_empty() {
            select.view_name = format!("{}_text", select.table_name);
        }
        let offset_select = select.as_offset(selection.row_id());
        let (sql, params) = offset_select
            .to_sql_count(&rltbl.pool.syntax().name())
            .unwrap_or_default();
        let y: RowID = rltbl
            .pool
            .query(&sql, params)
            .await?
            .try_into_value()
            .unwrap_or(-1);

        Ok((x, y))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tab {
    pub table: String,
    pub active: bool,
    pub url: String,
    pub count: String,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Selection {
    Row(RowID),
    Cell(RowID, String),
    Range(RowID, String, i32, i32),
}

impl Default for Selection {
    fn default() -> Self {
        Self::Row(Default::default())
    }
}

impl std::fmt::Display for Selection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let column_name = self.column_name();
        if column_name.is_empty() {
            write!(f, "{}", self.row_id())
        } else {
            write!(f, "{}:{column_name}", self.row_id())
        }
    }
}

impl TryFrom<&str> for Selection {
    type Error = String;

    fn try_from(value: &str) -> std::prelude::v1::Result<Self, Self::Error> {
        value.to_string().try_into()
    }
}

impl TryFrom<String> for Selection {
    type Error = String;

    fn try_from(value: String) -> std::prelude::v1::Result<Self, Self::Error> {
        if let Ok(row_id) = value.parse::<RowID>() {
            return Ok(Self::Row(row_id));
        }

        if value.contains(":") {
            let (row_id, column_name) = value.split_once(":").unwrap();
            if let Ok(row_id) = row_id.parse::<RowID>() {
                return Ok(Self::Cell(row_id, column_name.to_string()));
            }
        }

        Err(format!("Could not parse '{value}' to Selection"))
    }
}

impl From<Cursor> for Selection {
    fn from(cursor: Cursor) -> Self {
        Self::Cell(cursor.row, cursor.column)
    }
}

impl Selection {
    pub fn row_id(&self) -> RowID {
        match self {
            Selection::Row(row_id) => *row_id,
            Selection::Cell(row_id, _) => *row_id,
            Selection::Range(row_id, _, _, _) => *row_id,
        }
    }

    pub fn column_name(&self) -> String {
        match self {
            Selection::Row(_) => "",
            Selection::Cell(_, column) => column,
            Selection::Range(_, column, _, _) => column,
        }
        .to_string()
    }

    /// Get the index of this column in the result set, or -1.
    pub fn column_index(&self, columns: &[Column]) -> ColumnID {
        let column_name = self.column_name();
        if column_name.is_empty() {
            return -1;
        }
        columns
            .iter()
            .enumerate()
            .filter(|(_, col)| col.column == column_name)
            .map(|(i, _)| i as ColumnID)
            .nth(0)
            .unwrap_or(-1)
    }
}

#[cfg(test)]
mod tests {
    use crate::{core::RelatableBuilder, select::Select};

    use super::*;

    #[tokio::test]
    async fn test_find_selection() -> Result<()> {
        let rltbl = RelatableBuilder::test("test_find_selection")
            .init(true)
            .await?;
        let dataset = crate::demo::vaccine::Dataset::generate(1, 1);
        dataset.build(&rltbl).await?;

        let selection = Selection::try_from("100:value").unwrap_or_default();

        let select = Select::from("data");
        let result_set = rltbl.fetch(&select).await?;
        let actual = Page::find_selection(&rltbl, &result_set, &selection).await?;
        assert_eq!((5, 99), actual);

        let mut select = Select::from("data");
        select.order_by_desc("_order");
        let result_set = rltbl.fetch(&select).await?;
        let actual = Page::find_selection(&rltbl, &result_set, &selection).await?;
        assert_eq!((5, 140), actual);

        let mut select = Select::from("data");
        select.order_by("value");
        let result_set = rltbl.fetch(&select).await?;
        let actual = Page::find_selection(&rltbl, &result_set, &selection).await?;
        assert_eq!((5, 62), actual);

        let mut select = Select::from("data");
        select.order_by_desc("value");
        let result_set = rltbl.fetch(&select).await?;
        let actual = Page::find_selection(&rltbl, &result_set, &selection).await?;
        assert_eq!((5, 174), actual);

        rltbl.drop_test().await
    }
}
