use std::collections::{BTreeSet, HashMap};

use crate::{
    self as rltbl,
    core::Relatable,
    select::{Format, Select},
    user::Cursor,
};
use rltbl::{
    change::{Change, ChangeAction},
    column::{ColumnBuilder, Columns},
    core::{ColumnID, RowOrder, TableID, ORDER_SQL_TYPE},
    core::{RowID, ID_SQL_TYPE},
    simple_table::SimpleTable,
    table::Table,
};
use rltbl_db::{row, to_row, AnyPool, Row as DbRow, Value as DbValue};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use url::Url;

// Store either the changes or the undo/redo target.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct History {
    pub history_id: RowID,
    pub user: String,
    //datetime
    pub action: ChangeAction,
    pub target: Option<RowID>,
    pub changes: Vec<Change>,
    pub referer: String,
}

impl History {
    pub fn render(&self, tables: &HashMap<TableID, Table>) -> String {
        match self.changes.first() {
            Some(change) => change.render(tables),
            None => "No change".to_string(),
        }
    }

    /// Get the table IDs for all changes.
    pub fn table_ids(&self) -> Vec<RowID> {
        let table_id_set: BTreeSet<RowID> =
            self.changes.iter().flat_map(|c| c.table_ids()).collect();
        table_id_set.into_iter().collect()
    }

    /// Get the row IDs for all changes.
    pub fn row_ids(&self) -> Vec<RowID> {
        let row_id_set: BTreeSet<RowID> = self.changes.iter().flat_map(|c| c.row_ids()).collect();
        row_id_set.into_iter().collect()
    }

    /// Get the URL for this history.
    /// Relies on a Referer URL.
    pub async fn to_url(&self, rltbl: &Relatable) -> Result<String> {
        let cursor: Cursor = self.clone().into();
        let schema = rltbl.schema().await.unwrap_or_default();
        let cursor = schema.resolve_cursor(&cursor);
        let mut select = Select::from_url(rltbl, &self.referer).await;
        select.selection = Some(cursor.into());

        // WARN: This is kind of a hack.
        let url = Url::parse(&self.referer)?;
        let mut parts: Vec<&str> = match url.path_segments() {
            Some(segments) => segments.collect(),
            None => Vec::new(),
        };
        parts.pop();
        let base = format!("{}/{}", rltbl.root, parts.join("/"));

        let url = select.to_url(&base, &Format::Default)?;
        Ok(url)
    }
}

/// Represents the special "history" table.
pub struct HistoryTable<'a> {
    table_name: String,
    pool: &'a AnyPool,
}

impl<'a> SimpleTable for HistoryTable<'a> {
    fn table_name(&self) -> &str {
        &self.table_name
    }

    fn pool(&self) -> &AnyPool {
        self.pool
    }

    fn columns(&self) -> Columns {
        vec![
            ColumnBuilder::new(self.table_name(), "history_id")
                .sql_type("SERIAL")
                .primary_key(true)
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "user")
                .sql_type("TEXT")
                .not_null(true)
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "action")
                .sql_type("TEXT")
                .not_null(true)
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "target")
                .sql_type(ID_SQL_TYPE)
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "changes")
                .sql_type("JSON")
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "referer")
                .sql_type("TEXT")
                .build()
                .unwrap(),
        ]
        .into()
    }
}

impl<'a> HistoryTable<'a> {
    /// Create a new instance of UserTable from an AnyPool.
    pub fn connect(pool: &'a AnyPool) -> Self {
        Self {
            table_name: "history".to_owned(),
            pool,
        }
    }

    pub async fn append(&self, history: History) -> Result<History> {
        let mut row: DbRow = to_row(&history)?;
        row.map.shift_remove("history_id");
        let columns: Vec<&str> = row.keys().map(|c| c.as_str()).collect();
        let rows: Vec<History> = self
            .pool()
            .insert_returning(&self.table_name, &columns, [&row], &[])
            .await?
            .try_into_vec()?;
        Ok(rows.first().unwrap().clone())
    }

    pub async fn referer(&self, history_id: RowID, referer: &str) -> Result<()> {
        let row = row! { "history_id" => history_id, "referer" => referer };
        self.pool()
            .update(&self.table_name, &["history_id", "referer"], [&row])
            .await?;
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreviousValue {
    pub history_id: RowID,
    pub table_id: TableID,
    pub row_id: RowID,
    pub column_id: ColumnID,
    pub value: DbValue,
}

/// Represents the special "history" table.
pub struct PreviousValueTable<'a> {
    table_name: String,
    pool: &'a AnyPool,
}

impl<'a> SimpleTable for PreviousValueTable<'a> {
    fn table_name(&self) -> &str {
        &self.table_name
    }

    fn pool(&self) -> &AnyPool {
        self.pool
    }

    fn columns(&self) -> Columns {
        vec![
            ColumnBuilder::new(self.table_name(), "history_id")
                .sql_type(ID_SQL_TYPE)
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "table_id")
                .sql_type(ID_SQL_TYPE)
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "row_id")
                .sql_type(ID_SQL_TYPE)
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "column_id")
                .sql_type(ID_SQL_TYPE)
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "value")
                .sql_type("JSON")
                .build()
                .unwrap(),
        ]
        .into()
    }
}

impl<'a> PreviousValueTable<'a> {
    /// Create a new instance of UserTable from an AnyPool.
    pub fn connect(pool: &'a AnyPool) -> Self {
        Self {
            table_name: "previous_value".to_owned(),
            pool,
        }
    }

    pub async fn extend(
        &self,
        history_id: RowID,
        table_id: TableID,
        triples: &[(RowID, ColumnID, DbValue)],
    ) -> Result<Vec<PreviousValue>> {
        let rows: Vec<DbRow> = triples
            .iter()
            .cloned()
            .map(|(row_id, column_id, value)| PreviousValue {
                history_id,
                table_id,
                row_id,
                column_id,
                value,
            })
            .map(|r| to_row(&r))
            .collect::<Result<Vec<DbRow>, _>>()?;
        let columns = ["history_id", "table_id", "row_id", "column_id", "value"];
        let pos: Vec<PreviousValue> = self
            .pool()
            .insert_returning(&self.table_name, &columns, &rows, &[])
            .await?
            .try_into_vec()?;
        Ok(pos)
    }

    pub async fn get_by_history_id(&self, history_id: RowID) -> Result<Vec<PreviousValue>> {
        let sql = r#"SELECT * FROM "previous_value" WHERE "history_id" = $1;"#;
        let pos: Vec<PreviousValue> = self.pool.query(sql, [history_id]).await?.try_into_vec()?;
        Ok(pos)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PreviousOrder {
    pub history_id: RowID,
    pub table_id: TableID,
    pub row_id: RowID,
    pub order: RowOrder,
}

/// Represents the special "history" table.
pub struct PreviousOrderTable<'a> {
    table_name: String,
    pool: &'a AnyPool,
}

impl<'a> SimpleTable for PreviousOrderTable<'a> {
    fn table_name(&self) -> &str {
        &self.table_name
    }

    fn pool(&self) -> &AnyPool {
        self.pool
    }

    fn columns(&self) -> Columns {
        vec![
            ColumnBuilder::new(self.table_name(), "history_id")
                .sql_type(ID_SQL_TYPE)
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "table_id")
                .sql_type(ID_SQL_TYPE)
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "row_id")
                .sql_type(ID_SQL_TYPE)
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "order")
                .sql_type(ORDER_SQL_TYPE)
                .build()
                .unwrap(),
        ]
        .into()
    }
}

impl<'a> PreviousOrderTable<'a> {
    /// Create a new instance of UserTable from an AnyPool.
    pub fn connect(pool: &'a AnyPool) -> Self {
        Self {
            table_name: "previous_order".to_owned(),
            pool,
        }
    }

    pub async fn extend(
        &self,
        history_id: RowID,
        table_id: TableID,
        pairs: &[(RowID, RowOrder)],
    ) -> Result<Vec<PreviousOrder>> {
        let rows: Vec<DbRow> = pairs
            .iter()
            .cloned()
            .map(|(row_id, order)| PreviousOrder {
                history_id,
                table_id,
                row_id,
                order,
            })
            .map(|r| to_row(&r))
            .collect::<Result<Vec<DbRow>, _>>()?;
        let columns = ["history_id", "table_id", "row_id", "order"];
        let pos: Vec<PreviousOrder> = self
            .pool()
            .insert_returning(&self.table_name, &columns, &rows, &[])
            .await?
            .try_into_vec()?;
        Ok(pos)
    }

    pub async fn get_by_history_id(&self, history_id: RowID) -> Result<Vec<PreviousOrder>> {
        let sql = r#"SELECT * FROM "previous_order" WHERE "history_id" = $1;"#;
        let pos: Vec<PreviousOrder> = self.pool.query(sql, [history_id]).await?.try_into_vec()?;
        Ok(pos)
    }
}

#[cfg(test)]
mod tests {
    use crate::core::RelatableBuilder;

    use super::*;
    use indexmap::indexmap;
    use pretty_assertions::assert_eq;
    use rltbl_db::AnyPool;

    #[tokio::test]
    async fn test_history_ddl() {
        let pool = AnyPool::connect(":memory:").await.unwrap();
        let table = HistoryTable::connect(&pool);
        assert_eq!(
            r#"CREATE TABLE "history" (
  "history_id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "user" TEXT NOT NULL,
  "action" TEXT NOT NULL,
  "target" INTEGER,
  "changes" JSON,
  "referer" TEXT
);"#,
            table.ddl()
        )
    }

    #[tokio::test]
    async fn test_previous_value_ddl() {
        let pool = AnyPool::connect(":memory:").await.unwrap();
        let table = PreviousValueTable::connect(&pool);
        assert_eq!(
            r#"CREATE TABLE "previous_value" (
  "history_id" INTEGER,
  "table_id" INTEGER,
  "row_id" INTEGER,
  "column_id" INTEGER,
  "value" JSON
);"#,
            table.ddl()
        )
    }

    #[tokio::test]
    async fn test_previous_order_ddl() {
        let pool = AnyPool::connect(":memory:").await.unwrap();
        let table = PreviousOrderTable::connect(&pool);
        assert_eq!(
            r#"CREATE TABLE "previous_order" (
  "history_id" INTEGER,
  "table_id" INTEGER,
  "row_id" INTEGER,
  "order" BIGINT
);"#,
            table.ddl()
        )
    }

    #[tokio::test]
    async fn test_history_to_url() -> Result<()> {
        let rltbl = RelatableBuilder::test("test_history_to_url")
            .init(true)
            .await?;
        let dataset = crate::demo::vaccine::Dataset::generate(1, 1);
        dataset.build(&rltbl).await?;

        let schema = rltbl.schema().await?;
        let column_id = schema.column("data", "value").unwrap().id;

        let history = History {
            history_id: 0,
            user: "test".to_string(),
            action: ChangeAction::Do,
            target: None,
            changes: vec![Change::UpdateRows {
                table_id: 1,
                rows: vec![
                    indexmap! {"_id".to_string() => 100.into(),format!("c{column_id}") => "foo".into() },
                ],
            }],
            referer: "http://example.com/tableset/investigation/data".to_string(),
        };

        let actual = history.to_url(&rltbl).await?;
        let expected = "/tableset/investigation/data?selection=100:value";

        assert_eq!(expected, actual);

        rltbl.drop_test().await
    }
}
