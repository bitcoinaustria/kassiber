//! Schema for a device copy. A peer can select known layout variants, but
//! no SQL, column names or triggers ever come from the network.
use crate::{network_bindings, optional, schema, Error, Result};
use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub struct Layout {
    objects: Vec<Value>,
    pub mask: u32,
    pub digest: [u8; 32],
}

impl Layout {
    pub fn from_connection(conn: &Connection) -> Result<Self> {
        schema::verify(conn)?;
        let mut mask = u32::from(network_bindings::testnet4_allowed(conn)?);
        for (i, (group, _)) in optional::GROUPS.iter().enumerate() {
            if optional::present(conn, group)? {
                mask |= 2 << i;
            }
        }
        Self::new(mask)
    }

    pub fn new(mask: u32) -> Result<Self> {
        if mask >> (optional::GROUPS.len() + 1) != 0 {
            return Err(Error::migration("unknown replica layout"));
        }
        let manifest: Value = serde_json::from_str(schema::MANIFEST).expect("schema");
        let mut objects = manifest["objects"].as_array().expect("objects").clone();
        if mask & 1 != 0 {
            for object in &mut objects {
                if object[0] == "table" && object[1] == "book_network_bindings" {
                    object[3] = Value::String(network_bindings::wide_sql().to_string());
                }
            }
        }
        for (i, (group, _)) in optional::GROUPS.iter().enumerate() {
            if mask & (2 << i) != 0 {
                objects.extend_from_slice(optional::objects(group));
            }
        }
        let digest = Sha256::digest(serde_json::to_vec(&objects).expect("layout")).into();
        Ok(Self {
            objects,
            mask,
            digest,
        })
    }

    pub fn tables(&self) -> impl Iterator<Item = &str> {
        self.objects
            .iter()
            .filter(|o| o[0] == "table")
            .map(|o| o[1].as_str().expect("table"))
    }

    // Install indexes and triggers *after* loading. Replaying a historical
    // row must not emit a second edit or advance a derived index clock.
    pub fn create_tables(&self, conn: &Connection) -> Result<()> {
        self.create(conn, "table")
    }
    fn create(&self, conn: &Connection, kind: &str) -> Result<()> {
        for o in self.objects.iter().filter(|o| o[0] == kind) {
            if let Some(sql) = o[3].as_str() {
                conn.execute_batch(sql).map_err(crate::map_sqlite_error)?;
            }
        }
        Ok(())
    }
    pub fn finish(&self, conn: &Connection) -> Result<()> {
        for kind in ["index", "view", "trigger"] {
            self.create(conn, kind)?;
        }
        schema::verify(conn)?;
        if conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",
                [],
                |r| r.get::<_, bool>(0),
            )
            .map_err(crate::map_sqlite_error)?
        {
            return Err(Error::migration("inconsistent replica"));
        }
        Ok(())
    }
}
