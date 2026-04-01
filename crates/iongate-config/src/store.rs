//! Embedded KV store backed by redb.
//!
//! Stores gateway resources (routes, upstreams, plugins) as JSON values.
//! Used by Admin API for persistent CRUD operations.
//! On write, triggers hot reload notification.

use redb::{Database, ReadableTable, TableDefinition};
use std::path::Path;

const TABLE: TableDefinition<&str, &str> = TableDefinition::new("iongate");

/// Embedded KV store
pub struct Store {
    db: Database,
}

impl Store {
    /// Open or create a store at the given path
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let db = Database::create(path)
            .map_err(|e| StoreError(format!("open db: {}", e)))?;

        // Ensure table exists
        let txn = db.begin_write()
            .map_err(|e| StoreError(format!("begin write: {}", e)))?;
        {
            let _ = txn.open_table(TABLE)
                .map_err(|e| StoreError(format!("open table: {}", e)))?;
        }
        txn.commit()
            .map_err(|e| StoreError(format!("commit: {}", e)))?;

        Ok(Self { db })
    }

    /// Open an in-memory store (for testing)
    pub fn in_memory() -> Result<Self, StoreError> {
        let db = Database::builder()
            .create_with_backend(redb::backends::InMemoryBackend::new())
            .map_err(|e| StoreError(format!("create in-memory db: {}", e)))?;

        let txn = db.begin_write()
            .map_err(|e| StoreError(format!("begin write: {}", e)))?;
        {
            let _ = txn.open_table(TABLE)
                .map_err(|e| StoreError(format!("open table: {}", e)))?;
        }
        txn.commit()
            .map_err(|e| StoreError(format!("commit: {}", e)))?;

        Ok(Self { db })
    }

    /// Get a value by key
    pub fn get(&self, key: &str) -> Result<Option<String>, StoreError> {
        let txn = self.db.begin_read()
            .map_err(|e| StoreError(format!("begin read: {}", e)))?;
        let table = txn.open_table(TABLE)
            .map_err(|e| StoreError(format!("open table: {}", e)))?;
        match table.get(key) {
            Ok(Some(v)) => Ok(Some(v.value().to_string())),
            Ok(None) => Ok(None),
            Err(e) => Err(StoreError(format!("get: {}", e))),
        }
    }

    /// Set a key-value pair
    pub fn set(&self, key: &str, value: &str) -> Result<(), StoreError> {
        let txn = self.db.begin_write()
            .map_err(|e| StoreError(format!("begin write: {}", e)))?;
        {
            let mut table = txn.open_table(TABLE)
                .map_err(|e| StoreError(format!("open table: {}", e)))?;
            table.insert(key, value)
                .map_err(|e| StoreError(format!("insert: {}", e)))?;
        }
        txn.commit()
            .map_err(|e| StoreError(format!("commit: {}", e)))?;
        Ok(())
    }

    /// Delete a key
    pub fn delete(&self, key: &str) -> Result<bool, StoreError> {
        let txn = self.db.begin_write()
            .map_err(|e| StoreError(format!("begin write: {}", e)))?;
        let removed;
        {
            let mut table = txn.open_table(TABLE)
                .map_err(|e| StoreError(format!("open table: {}", e)))?;
            removed = table.remove(key)
                .map_err(|e| StoreError(format!("remove: {}", e)))?
                .is_some();
        }
        txn.commit()
            .map_err(|e| StoreError(format!("commit: {}", e)))?;
        Ok(removed)
    }

    /// List all keys with a given prefix
    pub fn list_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>, StoreError> {
        let txn = self.db.begin_read()
            .map_err(|e| StoreError(format!("begin read: {}", e)))?;
        let table = txn.open_table(TABLE)
            .map_err(|e| StoreError(format!("open table: {}", e)))?;

        let mut results = Vec::new();
        let iter = table.iter()
            .map_err(|e| StoreError(format!("iter: {}", e)))?;

        for entry in iter {
            let entry = entry.map_err(|e| StoreError(format!("entry: {}", e)))?;
            let key = entry.0.value().to_string();
            if key.starts_with(prefix) {
                results.push((key, entry.1.value().to_string()));
            }
        }
        Ok(results)
    }

    /// Store a JSON-serializable resource with a prefixed key.
    /// Key format: "{resource_type}/{id}" (e.g., "route/user-api")
    pub fn put_resource<T: serde::Serialize>(
        &self,
        resource_type: &str,
        id: &str,
        value: &T,
    ) -> Result<(), StoreError> {
        let key = format!("{}/{}", resource_type, id);
        let json = serde_json::to_string(value)
            .map_err(|e| StoreError(format!("serialize: {}", e)))?;
        self.set(&key, &json)
    }

    /// Get a JSON-deserializable resource by type and id.
    pub fn get_resource<T: serde::de::DeserializeOwned>(
        &self,
        resource_type: &str,
        id: &str,
    ) -> Result<Option<T>, StoreError> {
        let key = format!("{}/{}", resource_type, id);
        match self.get(&key)? {
            Some(json) => {
                let val = serde_json::from_str(&json)
                    .map_err(|e| StoreError(format!("deserialize: {}", e)))?;
                Ok(Some(val))
            }
            None => Ok(None),
        }
    }

    /// List all resources of a given type.
    pub fn list_resources<T: serde::de::DeserializeOwned>(
        &self,
        resource_type: &str,
    ) -> Result<Vec<T>, StoreError> {
        let prefix = format!("{}/", resource_type);
        let entries = self.list_prefix(&prefix)?;
        let mut resources = Vec::new();
        for (_, json) in entries {
            let val: T = serde_json::from_str(&json)
                .map_err(|e| StoreError(format!("deserialize: {}", e)))?;
            resources.push(val);
        }
        Ok(resources)
    }
}

#[derive(Debug)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StoreError: {}", self.0)
    }
}

impl std::error::Error for StoreError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_crud() {
        let store = Store::in_memory().unwrap();
        // Set
        store.set("key1", "value1").unwrap();
        // Get
        assert_eq!(store.get("key1").unwrap(), Some("value1".to_string()));
        // Update
        store.set("key1", "value2").unwrap();
        assert_eq!(store.get("key1").unwrap(), Some("value2".to_string()));
        // Delete
        assert!(store.delete("key1").unwrap());
        assert_eq!(store.get("key1").unwrap(), None);
        // Delete non-existent
        assert!(!store.delete("key1").unwrap());
    }

    #[test]
    fn test_get_missing_key() {
        let store = Store::in_memory().unwrap();
        assert_eq!(store.get("nonexistent").unwrap(), None);
    }

    #[test]
    fn test_list_prefix() {
        let store = Store::in_memory().unwrap();
        store.set("route/a", "1").unwrap();
        store.set("route/b", "2").unwrap();
        store.set("upstream/c", "3").unwrap();

        let routes = store.list_prefix("route/").unwrap();
        assert_eq!(routes.len(), 2);

        let upstreams = store.list_prefix("upstream/").unwrap();
        assert_eq!(upstreams.len(), 1);
    }

    #[test]
    fn test_resource_crud() {
        #[derive(Debug, serde::Serialize, serde::Deserialize, PartialEq)]
        struct TestRoute { name: String, path: String }

        let store = Store::in_memory().unwrap();
        let route = TestRoute { name: "user".into(), path: "/api/user".into() };

        store.put_resource("route", "user", &route).unwrap();
        let loaded: TestRoute = store.get_resource("route", "user").unwrap().unwrap();
        assert_eq!(loaded, route);

        let all: Vec<TestRoute> = store.list_resources("route").unwrap();
        assert_eq!(all.len(), 1);
    }

    #[test]
    fn test_resource_not_found() {
        let store = Store::in_memory().unwrap();
        let result: Option<serde_json::Value> = store.get_resource("route", "nope").unwrap();
        assert!(result.is_none());
    }
}
