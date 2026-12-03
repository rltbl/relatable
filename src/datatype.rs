//! # rltbl/relatable
//!
//! This is [relatable](crate) (rltbl::[datatype](crate::datatype)).

use crate::{
    self as rltbl,
    data_table::{DataTable, DataTableBuilder},
    schema::Schema,
    tsv_table::{read_table, UserRow, UserRows},
};
use rltbl::{
    column::Column,
    core::{Relatable, RowID, RowOrder},
    sql::{self, SqlParam},
    tsv_table::TsvTable,
};
use rltbl_db::{row, to_row, Row as DbRow, Value as DbValue};

use anyhow::Result;
use derive_builder::Builder;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    ops::{Deref, DerefMut},
};

/// Represents a column's datatype
#[derive(Builder, Clone, Debug, Serialize, Deserialize, PartialEq, PartialOrd, Ord, Eq)]
#[serde(default)]
#[builder(default, setter(into))]
pub struct Datatype {
    #[serde(rename = "_id")]
    pub id: RowID,
    #[serde(rename = "_order")]
    pub order: RowOrder,
    pub datatype: String,
    pub description: String,
    pub parent: String,
    pub condition: String,
    pub sql_type: String,
    pub format: String,
}

impl Default for Datatype {
    fn default() -> Self {
        Self {
            id: Default::default(),
            order: Default::default(),
            datatype: Default::default(),
            description: Default::default(),
            parent: "any".to_string(),
            condition: Default::default(),
            sql_type: Default::default(),
            format: Default::default(),
        }
    }
}

impl DatatypeBuilder {
    /// Create a new datatype.
    pub fn new(datatype: &str) -> Self {
        let mut new = Self::default();
        new.datatype = Some(datatype.to_owned());
        new
    }
}

impl Datatype {
    // TODO: break into smaller pieces
    /// Validate a column of a database table, optionally only for the given row, using the
    /// given transaction. Returns true whenever messages are inserted to the message table as a
    /// result of validation, and false otherwise.
    pub async fn validate(
        &self,
        column: &Column,
        rows: &[&RowID],
        rltbl: &Relatable,
    ) -> Result<bool> {
        tracing::debug!("validate {self:?} {column:?} {rows:?}");
        let unquoted_re = regex::Regex::new(r#"^['"](?P<unquoted>.*)['"]$"#)?;
        let mut messages_were_added = false;
        match self.condition.as_str() {
            "" => (),
            condition if condition.starts_with("equals(") => {
                let re = regex::Regex::new(r"^equals\((.+?)\)$")?;
                if let Some(captures) = re.captures(condition) {
                    let condition = &captures[1];
                    let condition = unquoted_re.replace(&condition, "$unquoted");
                    let mut sql_param_gen = SqlParam::new(&rltbl.pool.syntax().name());
                    let mut sql = format!(
                        r#"INSERT INTO "message"
                             ("added_by", "table", "row", "column", "value", "level", "rule",
                              "message")
                           SELECT
                             'rltbl' AS "added_by",
                             {sql_param_1} AS "table",
                             "_id" AS "row",
                             {sql_param_2} AS "column",
                             {casted_column} AS "value",
                             'error' AS "level",
                             {sql_param_3} AS "rule",
                             {sql_param_4} AS "message"
                           FROM "{table_name}_union"
                           WHERE {casted_column} != {sql_param_5}"#,
                        table_name = column.table,
                        casted_column =
                            sql::cast_column_as_text(&column.column, &rltbl.pool.syntax().name()),
                        sql_param_1 = sql_param_gen.next(),
                        sql_param_2 = sql_param_gen.next(),
                        sql_param_3 = sql_param_gen.next(),
                        sql_param_4 = sql_param_gen.next(),
                        sql_param_5 = sql_param_gen.next(),
                    );
                    let mut params: Vec<DbValue> = vec![
                        column.table.clone(),
                        column.column.clone(),
                        format!("datatype:{}", self.datatype),
                        format!("{} must be a {}", column.column, self.datatype),
                        condition.to_string(),
                    ]
                    .iter()
                    .map(|v| v.into())
                    .collect();
                    if rows.len() > 0 {
                        sql.push_str(&format!(
                            r#" AND "_id" IN({sql_params})"#,
                            sql_params = sql_param_gen.get_as_list(rows.len()),
                        ));
                        params.extend(rows.iter().map(|row| DbValue::from(**row)));
                    }
                    sql.push_str(r#" RETURNING 1 AS "inserted""#);
                    let rows = rltbl.pool.query(&sql, params).await?;
                    messages_were_added = rows.len() > 0;
                }
            }
            condition if condition.starts_with("in(") => {
                let re = regex::Regex::new(r"^in\((.+?)\)$").unwrap();
                if let Some(captures) = re.captures(condition) {
                    let list_separator = regex::Regex::new(r"\s*,\s*").unwrap();
                    let condition_list_str = &captures[1];
                    let condition_list = list_separator
                        .split(condition_list_str)
                        .map(|item| unquoted_re.replace(item, "$unquoted"))
                        .collect::<Vec<_>>();
                    let mut sql_param_gen = SqlParam::new(&rltbl.pool.syntax().name());
                    let mut sql = format!(
                        r#"INSERT INTO "message"
                             ("added_by", "table", "row", "column", "value", "level", "rule",
                              "message")
                           SELECT
                             'rltbl' AS "added_by",
                             {sql_param_1} AS "table",
                             "_id" AS "row",
                             {sql_param_2} AS "column",
                             {casted_column} AS "value",
                             'error' AS "level",
                             {sql_param_3} AS "rule",
                             {sql_param_4} AS "message"
                           FROM "{table_name}_union"
                           WHERE {casted_column} NOT IN ({sql_param_5})"#,
                        table_name = column.table,
                        casted_column =
                            sql::cast_column_as_text(&column.column, &rltbl.pool.syntax().name()),
                        sql_param_1 = sql_param_gen.next(),
                        sql_param_2 = sql_param_gen.next(),
                        sql_param_3 = sql_param_gen.next(),
                        sql_param_4 = sql_param_gen.next(),
                        sql_param_5 = sql_param_gen.get_as_list(condition_list.len()),
                    );
                    let mut params: Vec<DbValue> = vec![
                        column.table.clone(),
                        column.column.clone(),
                        format!("datatype:{}", self.datatype),
                        format!("{} must be a {}", column.column, self.datatype),
                    ]
                    .iter()
                    .map(|v| v.into())
                    .collect();
                    for item in &condition_list {
                        params.push(item.to_string().into())
                    }
                    if rows.len() > 0 {
                        sql.push_str(&format!(
                            r#" AND "_id" IN({sql_params})"#,
                            sql_params = sql_param_gen.get_as_list(rows.len()),
                        ));
                        params.extend(rows.iter().map(|row| DbValue::from(**row)));
                    }
                    sql.push_str(r#" RETURNING 1 AS "inserted""#);
                    let rows = rltbl.pool.query(&sql, params).await?;
                    messages_were_added = rows.len() > 0;
                }
            }
            condition if condition.starts_with("match(") => {
                let re = regex::Regex::new(r"^match\((.+?)\)$")?;
                if let Some(captures) = re.captures(condition) {
                    let condition = &captures[1];
                    let mut condition = unquoted_re.replace(&condition, "$unquoted").to_string();
                    // WARN: This is a hack.
                    if !condition.contains("^") {
                        condition = format!("^{condition}");
                    }
                    if !condition.contains("$") {
                        condition = format!("{condition}$");
                    }
                    let mut sql_param_gen = SqlParam::new(&rltbl.pool.syntax().name());
                    let mut sql = format!(
                        r#"INSERT INTO "message"
                             ("added_by", "table", "row", "column", "value", "level", "rule",
                              "message")
                           SELECT
                             'rltbl' AS "added_by",
                             {sql_param_1} AS "table",
                             "_id" AS "row",
                             {sql_param_2} AS "column",
                             "{column_name}" AS "value",
                             'error' AS "level",
                             {sql_param_3} AS "rule",
                             {sql_param_4} AS "message"
                           FROM "{table_name}_text"
                           WHERE {match_condition}"#,
                        table_name = column.table,
                        column_name = column.column,
                        sql_param_1 = sql_param_gen.next(),
                        sql_param_2 = sql_param_gen.next(),
                        sql_param_3 = sql_param_gen.next(),
                        sql_param_4 = sql_param_gen.next(),
                        match_condition = sql::regexp_mismatch(&column.column, &mut sql_param_gen),
                    );
                    let mut params: Vec<DbValue> = vec![
                        column.table.clone(),
                        column.column.clone(),
                        format!("datatype:{}", self.datatype),
                        format!("{} must be {}", column.column, self.description),
                        condition.to_string(),
                    ]
                    .iter()
                    .map(|v| v.into())
                    .collect();
                    if rows.len() > 0 {
                        sql.push_str(&format!(
                            r#" AND "_id" IN({sql_params})"#,
                            sql_params = sql_param_gen.get_as_list(rows.len()),
                        ));
                        params.extend(rows.iter().map(|row| DbValue::from(**row)));
                    }
                    sql.push_str(r#" RETURNING message_id, value"#);
                    // tracing::debug!("running {sql} with {params:?}");
                    let rows = rltbl.pool.query(&sql, params).await?;

                    // Suggest trimmed value.
                    if self.datatype == "trimmed" {
                        for row in &rows.rows {
                            let message_id =
                                row.get("message_id").unwrap().as_i32().unwrap_or_default();
                            let value = row
                                .get("value")
                                .and_then(|v| Some(v.to_string()))
                                .unwrap_or_default();
                            let trimmed = value.trim();
                            if trimmed != value {
                                rltbl
                                    .pool
                                    .update(
                                        "message",
                                        &["message_id", "suggestion", "confidence"],
                                        &[row! {
                                            "message_id" => message_id,
                                            "suggestion" => trimmed,
                                            "confidence" => 100
                                        }],
                                    )
                                    .await?;
                            }
                        }
                    }

                    messages_were_added = rows.len() > 0;
                }
            }
            invalid => tracing::warn!("Unrecognized datatype condition '{invalid}'"),
        };

        Ok(messages_were_added)
    }
}

impl Into<UserRow> for Datatype {
    fn into(self) -> UserRow {
        let db_row = row! {
            "datatype" => self.datatype,
            "parent" => self.parent,
            "condition" => self.condition,
            "sql_type" => self.sql_type,
            "format" => self.format,
            "description" => self.description,
        };
        db_row.into()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Datatypes {
    map: IndexMap<String, Datatype>,
}

impl Deref for Datatypes {
    type Target = IndexMap<String, Datatype>;

    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl DerefMut for Datatypes {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.map
    }
}

impl Datatypes {
    // Returns an [IndexMap] representing all of the built-in datatypes, indexed by datatype name
    pub fn builtins() -> Self {
        Datatypes {
            map: [
                DatatypeBuilder::new("any")
                    .description("any string")
                    .parent("")
                    .sql_type("TEXT")
                    .build()
                    .unwrap(),
                DatatypeBuilder::new("empty")
                    .description("the empty string")
                    .parent("any")
                    .condition("equals('')")
                    .build()
                    .unwrap(),
                DatatypeBuilder::new("text")
                    .description("any string except the empty string")
                    .parent("any")
                    .condition(r"match(.+)")
                    .build()
                    .unwrap(),
                DatatypeBuilder::new("trimmed")
                    .description("text that does not begin or end with whitespace")
                    .parent("text")
                    .condition(r"match(\S(.*\S)?)")
                    .build()
                    .unwrap(),
                DatatypeBuilder::new("line")
                    .description("a trimmed line of text")
                    .parent("trimmed")
                    .condition(r"match(\S([^\n]*\S)?)")
                    .build()
                    .unwrap(),
                DatatypeBuilder::new("paragraph")
                    .description("one or more sentences")
                    .parent("line")
                    .condition(r"match(\S([^\n]*\S)?)")
                    .build()
                    .unwrap(),
                DatatypeBuilder::new("sentence")
                    .description("a sentence")
                    .parent("paragraph")
                    .condition(r"match(\S([^\n]*\S)?)")
                    .build()
                    .unwrap(),
                DatatypeBuilder::new("phrase")
                    .description("one or more words")
                    .parent("line")
                    .condition(r"match(\S([^\n]*\S)?)")
                    .build()
                    .unwrap(),
                DatatypeBuilder::new("nonspace")
                    .description("text without whitespace")
                    .parent("line")
                    .condition(r"match(\S+)")
                    .build()
                    .unwrap(),
                DatatypeBuilder::new("word")
                    .description("a single word: letters, numbers, underscore")
                    .parent("nonspace")
                    .condition(r"match(\w+)")
                    .build()
                    .unwrap(),
                DatatypeBuilder::new("number")
                    .description("a number")
                    .parent("nonspace")
                    .sql_type("REAL")
                    .condition(r"match(-?\d+(\.\d+)?)")
                    .build()
                    .unwrap(),
                DatatypeBuilder::new("integer")
                    .description("an integer")
                    .parent("number")
                    .sql_type("INTEGER")
                    .condition(r"match(-?\d+)")
                    .build()
                    .unwrap(),
                DatatypeBuilder::new("decimal")
                    .description("a decimal number")
                    .parent("number")
                    .sql_type("REAL")
                    .condition(r"match(-?\d+\.\d+)")
                    .build()
                    .unwrap(),
            ]
            .into_iter()
            .map(|dt| (dt.datatype.clone(), dt))
            .collect::<IndexMap<_, _>>(),
        }
    }

    /// Get the sql_type of the given datatype, or its closest ancestor.
    /// The default sql_type is "text".
    pub fn sql_type(&self, datatype: &Datatype) -> String {
        match datatype.sql_type.as_str() {
            "" => match self.parent(datatype) {
                Some(parent) => self.sql_type(&parent),
                None => "text".to_owned(),
            },
            sql_type => sql_type.to_owned(),
        }
    }

    /// Get the parent Datatype from the full list of datatypes.
    pub fn parent(&self, datatype: &Datatype) -> Option<&Datatype> {
        self.get(&datatype.parent)
    }

    /// Extract a vector of ancestors for this datatype,
    /// starting with itself.
    pub fn ancestors<'a>(&'a self, datatype: &'a Datatype) -> Vec<&'a Datatype> {
        let mut ancestors = vec![datatype];
        match self.parent(datatype) {
            Some(parent) => ancestors.extend(self.ancestors(&parent)),
            None => (),
        }
        ancestors
    }
}

/// Represents the special "datatype" table.
pub struct DatatypeTable<'a> {
    table: DataTable<'a>,
}

impl<'a> Deref for DatatypeTable<'a> {
    type Target = DataTable<'a>;

    fn deref(&self) -> &Self::Target {
        &self.table
    }
}

impl<'a> DatatypeTable<'a> {
    pub fn from(table: DataTable<'a>) -> Self {
        Self { table }
    }

    /// Create tables and fill with default rows.
    pub async fn init(&self) -> Result<()> {
        let path = "src/schema/datatype.tsv";
        let mut builder = DataTableBuilder::from_path(path);
        builder.table_id(3);
        builder.columns(Schema::default().columns("datatype"));
        let datatypes: Vec<Datatype> = Datatypes::builtins()
            .values()
            .into_iter()
            .cloned()
            .collect();
        for datatype in datatypes {
            builder.to_row(&datatype)?;
        }

        builder.create_table(&self.pool).await?;
        Ok(())
    }

    /// Read a TSV file and merge it into this table.
    /// If the datatype name matches, use it, updating if required.
    /// Otherwise create the datatype.
    pub async fn merge_tsv(&self, path: &str) -> Result<()> {
        let rows = read_table(path)?;
        self.merge_rows(rows).await
    }

    /// Merge a vector of rows into this table.
    /// If the datatype name matches, use it, updating if required.
    /// Otherwise create the datatype.
    pub async fn merge_rows(&self, rows: UserRows) -> Result<()> {
        let datatypes = self.get().await;
        for row in rows.rows {
            let name = row.get("datatype").expect("datatype column").to_string();
            let mut found = false;
            if let Some(datatype) = datatypes.get(&name) {
                tracing::debug!("Found matching datatype: {name}");
                found = true;
                let old_row: UserRow = datatype.clone().into();
                let update_row = row.without(&old_row);
                if !update_row.is_empty() {
                    tracing::debug!("Updating datatype: {update_row:?}");
                    let pair = (datatype.id, update_row);
                    self.update(&[pair]).await?;
                }
            }
            if !found {
                tracing::debug!("Creating new datatype: {name}");
                let rows = UserRows { rows: vec![row] };
                self.append(rows).await?;
            }
        }
        Ok(())
    }

    /// Insert these datatypes into the "datatype" table,
    /// returning the results.
    pub async fn add(&self, datatypes: &[&Datatype]) -> Result<Vec<Datatype>> {
        let rows: Vec<DbRow> = datatypes
            .iter()
            .map(|d| to_row(d))
            .collect::<Result<Vec<DbRow>, _>>()?;
        let rows = rows.into_iter().map(|row| row.into()).collect();
        let rows = UserRows { rows };
        self.append(rows).await?;
        let datatype_names: BTreeSet<String> =
            datatypes.iter().map(|d| d.datatype.clone()).collect();
        let new_datatypes: Vec<Datatype> = self
            .get()
            .await
            .iter()
            .filter(|(k, _)| datatype_names.contains(k.as_str()))
            .map(|(_, v)| v.clone())
            .collect();
        Ok(new_datatypes)
    }

    /// Get all the dataypes from the datatype table.
    /// Built-in datatypes override rows found in the table.
    /// If the datatype table does not exist, just return buildins.
    pub async fn get(&self) -> Datatypes {
        let datatypes: Vec<Datatype> = self
            .pool
            .query(&format!(r#"SELECT * FROM "{}""#, self.name), ())
            .await
            .and_then(|db_rows| db_rows.remove_nulls().try_into_vec())
            .unwrap_or_default();
        let mut map = datatypes
            .into_iter()
            .map(|dt: Datatype| (dt.datatype.to_string(), dt))
            .collect::<IndexMap<_, _>>();
        map.extend(Datatypes::builtins().map);
        Datatypes { map }
    }

    // validate the "datatype" table
}

#[cfg(test)]
mod tests {
    use crate::core::RelatableBuilder;

    use super::*;
    use pretty_assertions::assert_eq;

    #[tokio::test]
    async fn test_init() -> Result<()> {
        let rltbl = RelatableBuilder::test("test_datatype_init")
            .init(true)
            .await?;

        let count: u64 = rltbl
            .pool
            .query("SELECT count(1) FROM datatype", ())
            .await?
            .try_into_value()?;
        assert_eq!(count, Datatypes::builtins().len() as u64);

        rltbl.drop_test().await
    }

    #[tokio::test]
    async fn test_datatype_merge() -> Result<()> {
        let rltbl = RelatableBuilder::test("test_datatype_merge")
            .init(true)
            .await?;
        let datatype_table = rltbl.datatype_table().await?;

        let rows: UserRows = vec![
            row! {
                "datatype" => "text",
            },
            row! {
                "datatype" => "line",
                "parent" => "text",
                "description" => "a new description",
            },
            row! {
                "datatype" => "float",
                "parent" => "word",
                "sql_type" => "REAL",
                "description" => "a floating point number",
            },
        ]
        .into();

        let mut expected = datatype_table.get().await;
        // WARN: Default datatypes override any changes here.
        // expected[2].description = String::new();
        expected.insert(
            "float".to_string(),
            Datatype {
                id: 14,
                order: 14000,
                datatype: "float".to_string(),
                parent: "word".to_string(),
                sql_type: "REAL".to_string(),
                description: "a floating point number".to_string(),
                ..Default::default()
            },
        );

        datatype_table.merge_rows(rows).await?;
        let actual = datatype_table.get().await;

        assert_eq!(expected, actual);

        rltbl.drop_test().await
    }

    #[tokio::test]
    async fn test_add() -> Result<()> {
        let rltbl = RelatableBuilder::test("test_datatype_add")
            .init(true)
            .await?;
        let table = rltbl.datatype_table().await?;

        let test = DatatypeBuilder::new("test")
            .description("test datatype")
            .id(14)
            .order(14000)
            .build()
            .unwrap();
        table.add(&[&test]).await?;

        let count: u64 = rltbl
            .pool
            .query("SELECT count(1) FROM datatype", ())
            .await?
            .try_into_value()?;
        assert_eq!(count as usize, Datatypes::builtins().len() + 1);
        assert_eq!(&test, table.get().await.get("test").unwrap());

        rltbl.drop_test().await
    }

    #[tokio::test]
    async fn test_priority() -> Result<()> {
        // built-ins take priority over rows from the table
        let rltbl = RelatableBuilder::test("test_datatype_priority")
            .init(true)
            .await?;
        let table = rltbl.datatype_table().await?;

        rltbl
            .pool
            .execute("UPDATE t3 SET c15 = 'FOO' WHERE c10 = 'text'", ())
            .await?;
        assert_eq!(
            Datatypes::builtins().get("text").unwrap(),
            table.get().await.get("text").unwrap()
        );

        rltbl.drop_test().await
    }

    #[tokio::test]
    async fn test_ancestors() -> Result<()> {
        // built-ins take priority over rows from the table
        let datatypes = Datatypes::builtins();
        let integer = datatypes.get("integer").unwrap();
        let ancestors = datatypes.ancestors(integer);
        assert_eq!(
            ancestors,
            vec![
                datatypes.get("integer").unwrap(),
                datatypes.get("number").unwrap(),
                datatypes.get("nonspace").unwrap(),
                datatypes.get("line").unwrap(),
                datatypes.get("trimmed").unwrap(),
                datatypes.get("text").unwrap(),
                datatypes.get("any").unwrap(),
            ]
        );
        Ok(())
    }
}
