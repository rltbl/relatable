use crate::{self as rltbl, history::History};
use rltbl::{
    column::{ColumnBuilder, Columns},
    core::RowID,
    simple_table::SimpleTable,
};
use rltbl_db::{to_row, values, AnyPool, Row as DbRow, Value as DbValue};

use anyhow::Result;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::to_value;

// Minimal fields for a user.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    pub color: String,
}

// TODO: Handle ranges of columns and rows.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cursor {
    pub table: String,
    pub row: RowID,
    pub column: String,
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            table: "table".to_string(),
            row: 1,
            column: "table".to_string(),
        }
    }
}

impl From<History> for Cursor {
    fn from(history: History) -> Self {
        history
            .changes
            .first()
            .cloned()
            .and_then(|c| Some(c.into()))
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct UserCursor {
    pub name: String,
    pub color: String,
    pub cursor: Cursor,
    pub datetime: String,
}

impl UserCursor {
    pub fn new(username: &str) -> Self {
        let color = random_color::RandomColor::new().to_hex();
        Self {
            name: username.to_string(),
            color,
            ..Default::default()
        }
    }
}

impl Into<Account> for UserCursor {
    fn into(self) -> Account {
        Account {
            name: self.name.to_string(),
            color: self.color.to_string(),
        }
    }
}

/// Represents the special "user" table.
pub struct UserTable<'a> {
    // This table_name is "user" by default.
    table_name: String,
    pool: &'a AnyPool,
}

impl<'a> SimpleTable for UserTable<'a> {
    fn table_name(&self) -> &str {
        &self.table_name
    }

    fn pool(&self) -> &AnyPool {
        self.pool
    }

    fn columns(&self) -> Columns {
        vec![
            ColumnBuilder::new(self.table_name(), "name")
                .sql_type("TEXT")
                .primary_key(true)
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "color")
                .sql_type("TEXT")
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "cursor")
                .sql_type("JSON")
                .build()
                .unwrap(),
            ColumnBuilder::new(self.table_name(), "datetime")
                .sql_type("TIMESTAMP")
                .sql_default("CURRENT_TIMESTAMP")
                .build()
                .unwrap(),
        ]
        .into()
    }
}

impl<'a> UserTable<'a> {
    /// Create a new instance of UserTable from an AnyPool.
    pub fn connect(pool: &'a AnyPool) -> Self {
        Self {
            table_name: "user".to_owned(),
            pool,
        }
    }

    /// Get a user by name, or create an entry for that name.
    pub async fn get(&self, username: &str) -> Option<UserCursor> {
        // TODO: Handle datetime natively?
        let sql = r#"SELECT name, color, cursor, CAST(datetime AS TEXT) AS datetime FROM "user" WHERE name = $1 LIMIT 1"#;
        let rows = self.pool.query(sql, &[username]).await.unwrap_or_default();
        // println!("User.get {rows:?}");
        if rows.rows.is_empty() {
            return None;
        }
        let mut users: Vec<UserCursor> = rows.try_into_vec().unwrap_or_default();
        if users.is_empty() {
            panic!("user could not be parsed");
        }
        users.pop()
    }

    /// Get a user by name, or create an entry for that name.
    pub async fn get_or_insert(&self, username: &str) -> UserCursor {
        if let Some(user) = self.get(username).await {
            return user;
        }
        let user = UserCursor::new(username);
        let row: DbRow = to_row(&user).expect("valid user row");
        self.pool
            .insert("user", &["name", "color", "cursor"], [&row])
            .await
            .unwrap();
        self.get(username).await.expect("newly created user")
    }

    /// Updates the cursor field in the user table for the user associated with the given
    /// changeset.
    pub async fn update_cursor(&self, username: &str, cursor: &Cursor) -> Result<()> {
        let value = to_value(&cursor).unwrap_or_default();
        let sql = format!(
            r#"UPDATE "user"
               SET "cursor" = $1, "datetime" = CURRENT_TIMESTAMP
               WHERE "name" = $2"#,
        );
        self.pool
            .execute(&sql, values![DbValue::Json(value), username])
            .await?;
        Ok(())
    }

    /// Return a list of all users.
    pub async fn list(&self) -> Vec<UserCursor> {
        let sql = r#"SELECT "name", "color", "cursor", CAST("datetime" AS TEXT) AS "datetime" FROM "user" ORDER BY "name""#;
        self.pool
            .query(sql, ())
            .await
            .unwrap_or_default()
            .remove_nulls()
            .try_into_vec()
            .unwrap_or_default()
    }

    /// Return a map of recent users.
    pub async fn recent(&self) -> Vec<UserCursor> {
        let condition = match self.pool.syntax().name() {
            "sqlite" => "datetime('now', '-1 hour')",
            "postgres" => "NOW() - interval '1 hour'",
            _ => unimplemented!(),
        };
        let sql = format!(
            r#"
SELECT "name", "color", "cursor", CAST("datetime" AS TEXT) AS "datetime"
FROM "user"
WHERE "datetime" > {condition}
ORDER BY "name"
            "#
        );
        self.pool
            .query(&sql, ())
            .await
            .unwrap_or_default()
            .remove_nulls()
            .try_into_vec()
            .unwrap_or_default()
    }

    /// Return a map from user name to users.
    pub async fn map(&self) -> IndexMap<String, UserCursor> {
        self.list()
            .await
            .into_iter()
            .map(|user| (user.name.to_string(), user))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::core::RelatableBuilder;

    use super::*;
    use anyhow::Result;
    use pretty_assertions::assert_eq;
    use rltbl_db::AnyPool;
    use serde_json;

    #[tokio::test]
    async fn test_ddl() {
        let pool = AnyPool::connect(":memory:").await.unwrap();
        let table = UserTable::connect(&pool);
        assert_eq!(
            r#"CREATE TABLE "user" (
  "name" TEXT PRIMARY KEY,
  "color" TEXT,
  "cursor" JSON,
  "datetime" TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);"#,
            table.ddl()
        )
    }

    // Test inner JSON string.
    #[tokio::test]
    async fn test_user() -> Result<()> {
        let user_cursor = UserCursor {
            name: "john".to_owned(),
            color: "#000000".to_owned(),
            cursor: Cursor {
                table: "foo".to_owned(),
                row: 1,
                column: "bar".to_owned(),
            },
            datetime: "2025-01-01T00:00:00".to_owned(),
        };
        let string = r##"{"name":"john","color":"#000000","cursor":{"table":"foo","row":1,"column":"bar"},"datetime":"2025-01-01T00:00:00"}"##;
        assert_eq!(serde_json::from_str::<UserCursor>(&string)?, user_cursor,);
        assert_eq!(serde_json::to_string(&user_cursor)?, string,);
        Ok(())
    }

    #[tokio::test]
    async fn test_user_insert() -> Result<()> {
        let rltbl = RelatableBuilder::test("test_user_insert")
            .init(true)
            .await?;
        let table = rltbl.user_table();

        let user1 = table.get_or_insert("foo").await;
        let user2 = table.get_or_insert("foo").await;
        assert_eq!(user1, user2);

        let cursor = Cursor {
            table: "penguin".to_string(),
            row: 2,
            column: "species".to_string(),
        };
        table.update_cursor("foo", &cursor).await?;
        let user3 = table.get_or_insert("foo").await;
        assert_ne!(user1, user3);

        // assert!(false, "DONE");
        rltbl.drop_test().await
    }

    #[tokio::test]
    async fn test_user_recent() -> Result<()> {
        let rltbl = RelatableBuilder::test("test_user_recent")
            .init(true)
            .await?;
        let table = rltbl.user_table();

        let user1 = table.get_or_insert("user1").await;
        let actual = table.list().await;
        println!("{actual:?}");
        assert_eq!(1, actual.len());

        let datetime = match rltbl.pool.syntax().name() {
            "sqlite" => "datetime('now', '-1 day')",
            "postgres" => "NOW() - interval '1 day'",
            _ => unimplemented!(),
        };
        let sql = format!(
            r#"INSERT INTO "user" VALUES ('user2', '#000000', '{{"table":"table","row":1,"column":"table"}}', {datetime})"#
        );
        rltbl.pool.execute(&sql, ()).await?;

        let actual = table.list().await;
        println!("{actual:?}");
        assert_eq!(2, actual.len());

        let expected = vec![user1];
        let actual = table.recent().await;
        println!("{actual:?}");
        assert_eq!(expected, actual);

        // assert!(false, "DONE");
        rltbl.drop_test().await
    }
}
