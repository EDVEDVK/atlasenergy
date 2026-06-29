use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusqlite::{params, Connection};
use serde::Serialize;
use serde_json::Value;

#[derive(Clone)]
pub struct EventStore {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EventRecord {
    pub id: i64,
    pub ts: String,
    pub event_type: String,
    pub topic: Option<String>,
    pub title: Option<String>,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnergyDealRecord {
    pub id: i64,
    pub event_id: i64,
    pub ts: String,
    pub deal_type: String,
    pub continent: Option<String>,
    pub source_name: Option<String>,
    pub receiver_name: Option<String>,
    pub receiver_continent: Option<String>,
    pub transferable_gw: Option<f64>,
    pub delivered_mw: Option<f64>,
    pub estimated_mw: Option<f64>,
    pub payload: Value,
}

#[derive(Debug, Clone)]
pub struct EnergyDealDraft {
    pub deal_type: String,
    pub continent: Option<String>,
    pub source_name: Option<String>,
    pub receiver_name: Option<String>,
    pub receiver_continent: Option<String>,
    pub transferable_gw: Option<f64>,
    pub delivered_mw: Option<f64>,
    pub estimated_mw: Option<f64>,
    pub payload: Value,
}

impl EventRecord {
    #[cfg(test)]
    pub fn from_payload(id: i64, ts: String, payload: Value) -> Self {
        Self {
            id,
            ts,
            event_type: string_field(&payload, "type").unwrap_or_else(|| "unknown".to_string()),
            topic: string_field(&payload, "topic"),
            title: event_title(&payload),
            payload,
        }
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

impl EnergyDealRecord {
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

impl EventStore {
    pub fn from_env() -> anyhow::Result<Self> {
        let path = std::env::var("ATLAS_DB_PATH")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("atlas.sqlite3"));
        Self::open(path)
    }

    pub fn open(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent)?;
        }
        Self::from_connection(Connection::open(path)?)
    }

    pub fn memory() -> anyhow::Result<Self> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(conn: Connection) -> anyhow::Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let store = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        store.migrate()?;
        Ok(store)
    }

    pub fn record(&self, payload: Value) {
        if let Err(err) = self.record_inner(payload) {
            tracing::warn!(error = %err, "failed to persist broadcast event");
        }
    }

    pub async fn recent_events(&self, limit: usize) -> anyhow::Result<Vec<EventRecord>> {
        self.query_events("events", limit)
    }

    pub async fn recent_messages(&self, limit: usize) -> anyhow::Result<Vec<EventRecord>> {
        self.query_events("ui_messages", limit)
    }

    pub async fn recent_energy_deals(&self, limit: usize) -> anyhow::Result<Vec<EnergyDealRecord>> {
        let limit = normalized_limit(limit);
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SQLite connection lock poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT id, event_id, ts, deal_type, continent, source_name, receiver_name,
                    receiver_continent, transferable_gw, delivered_mw, estimated_mw, payload
             FROM energy_deals
             ORDER BY id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            let payload_text: String = row.get(11)?;
            let payload = serde_json::from_str(&payload_text).unwrap_or(Value::Null);
            Ok(EnergyDealRecord {
                id: row.get(0)?,
                event_id: row.get(1)?,
                ts: row.get(2)?,
                deal_type: row.get(3)?,
                continent: row.get(4)?,
                source_name: row.get(5)?,
                receiver_name: row.get(6)?,
                receiver_continent: row.get(7)?,
                transferable_gw: row.get(8)?,
                delivered_mw: row.get(9)?,
                estimated_mw: row.get(10)?,
                payload,
            })
        })?;

        let mut records = Vec::new();
        for row in rows {
            records.push(row?);
        }
        records.reverse();
        Ok(records)
    }

    fn migrate(&self) -> anyhow::Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SQLite connection lock poisoned"))?;
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts TEXT NOT NULL,
                event_type TEXT NOT NULL,
                topic TEXT,
                title TEXT,
                payload TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_events_type_id ON events(event_type, id);
            CREATE INDEX IF NOT EXISTS idx_events_topic_id ON events(topic, id);

            CREATE TABLE IF NOT EXISTS ui_messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                event_id INTEGER NOT NULL,
                ts TEXT NOT NULL,
                event_type TEXT NOT NULL,
                topic TEXT,
                title TEXT,
                payload TEXT NOT NULL,
                FOREIGN KEY(event_id) REFERENCES events(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS idx_ui_messages_id ON ui_messages(id);

            CREATE TABLE IF NOT EXISTS energy_deals (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                event_id INTEGER NOT NULL,
                ts TEXT NOT NULL,
                deal_type TEXT NOT NULL,
                continent TEXT,
                source_name TEXT,
                receiver_name TEXT,
                receiver_continent TEXT,
                transferable_gw REAL,
                delivered_mw REAL,
                estimated_mw REAL,
                payload TEXT NOT NULL,
                FOREIGN KEY(event_id) REFERENCES events(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS idx_energy_deals_id ON energy_deals(id);
            ",
        )?;
        Ok(())
    }

    fn record_inner(&self, payload: Value) -> anyhow::Result<()> {
        let ts = chrono::Utc::now().to_rfc3339();
        let event_type = string_field(&payload, "type").unwrap_or_else(|| "unknown".to_string());
        let topic = string_field(&payload, "topic");
        let title = event_title(&payload);
        let payload_text = serde_json::to_string(&payload)?;
        let deals = extract_energy_deals(&payload);

        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SQLite connection lock poisoned"))?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO events (ts, event_type, topic, title, payload) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![ts, event_type, topic, title, payload_text],
        )?;
        let event_id = tx.last_insert_rowid();

        tx.execute(
            "INSERT INTO ui_messages (event_id, ts, event_type, topic, title, payload)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![event_id, ts, event_type, topic, title, payload_text],
        )?;

        for deal in deals {
            tx.execute(
                "INSERT INTO energy_deals (
                    event_id, ts, deal_type, continent, source_name, receiver_name,
                    receiver_continent, transferable_gw, delivered_mw, estimated_mw, payload
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    event_id,
                    ts,
                    deal.deal_type,
                    deal.continent,
                    deal.source_name,
                    deal.receiver_name,
                    deal.receiver_continent,
                    deal.transferable_gw,
                    deal.delivered_mw,
                    deal.estimated_mw,
                    serde_json::to_string(&deal.payload)?,
                ],
            )?;
        }

        tx.commit()?;
        Ok(())
    }

    fn query_events(&self, table: &str, limit: usize) -> anyhow::Result<Vec<EventRecord>> {
        let limit = normalized_limit(limit);
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow::anyhow!("SQLite connection lock poisoned"))?;
        let sql = format!(
            "SELECT id, ts, event_type, topic, title, payload FROM {table} ORDER BY id DESC LIMIT ?1"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            let payload_text: String = row.get(5)?;
            let payload = serde_json::from_str(&payload_text).unwrap_or(Value::Null);
            Ok(EventRecord {
                id: row.get(0)?,
                ts: row.get(1)?,
                event_type: row.get(2)?,
                topic: row.get(3)?,
                title: row.get(4)?,
                payload,
            })
        })?;

        let mut records = Vec::new();
        for row in rows {
            records.push(row?);
        }
        records.reverse();
        Ok(records)
    }
}

pub fn extract_energy_deals(payload: &Value) -> Vec<EnergyDealDraft> {
    match string_field(payload, "type").as_deref() {
        Some("energy") => {
            let mut deals: Vec<EnergyDealDraft> = payload
                .get("continents")
                .and_then(Value::as_array)
                .map(|continents| continents.iter().filter_map(route_book_deal).collect())
                .unwrap_or_default();
            deals.extend(extract_active_deals(payload));
            deals
        }
        Some("energy_deals") | Some("deals") | Some("deal") => extract_active_deals(payload),
        Some("finding") if string_field(payload, "topic").as_deref() == Some("energy") => payload
            .get("item")
            .and_then(finding_deal)
            .into_iter()
            .collect(),
        Some("receivers") => payload
            .get("dispatch")
            .and_then(receiver_deal)
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

fn extract_active_deals(payload: &Value) -> Vec<EnergyDealDraft> {
    let mut deals = Vec::new();
    for key in ["active_deals", "deals"] {
        if let Some(items) = payload.get(key).and_then(Value::as_array) {
            deals.extend(items.iter().filter_map(active_relay_deal));
        }
    }
    if let Some(deal) = payload.get("deal").and_then(active_relay_deal) {
        deals.push(deal);
    }
    if deals.is_empty() {
        if let Some(deal) = active_relay_deal(payload) {
            deals.push(deal);
        }
    }
    deals
}

fn route_book_deal(item: &Value) -> Option<EnergyDealDraft> {
    Some(EnergyDealDraft {
        deal_type: "route_book".to_string(),
        continent: string_field(item, "continent").or_else(|| string_field(item, "name")),
        source_name: string_field(item, "source_name"),
        receiver_name: item
            .get("receiver")
            .and_then(|value| string_field(value, "name"))
            .or_else(|| string_field(item, "receiver_name")),
        receiver_continent: item
            .get("receiver")
            .and_then(|value| string_field(value, "continent"))
            .or_else(|| string_field(item, "destination_continent")),
        transferable_gw: numeric_field(item, "simulation_transferable_gw"),
        delivered_mw: None,
        estimated_mw: None,
        payload: item.clone(),
    })
}

fn active_relay_deal(item: &Value) -> Option<EnergyDealDraft> {
    let source = item.get("source").unwrap_or(&Value::Null);
    let receiver = item.get("receiver").unwrap_or(&Value::Null);
    let source_name = string_field(source, "name")
        .or_else(|| string_field(item, "source_name"))
        .or_else(|| string_field(item, "chosen_transmitter"));
    let receiver_name = string_field(receiver, "name")
        .or_else(|| string_field(item, "receiver_name"))
        .or_else(|| string_field(item, "chosen_receiver"));
    let delivered_mw = numeric_field(item, "delivered_mw").or_else(|| numeric_field(item, "mw"));
    let transferable_gw = numeric_field(item, "transferable_gw");
    let estimated_mw = numeric_field(item, "estimated_mw");
    if source_name.is_none()
        && receiver_name.is_none()
        && delivered_mw.is_none()
        && transferable_gw.is_none()
        && estimated_mw.is_none()
    {
        return None;
    }

    Some(EnergyDealDraft {
        deal_type: string_field(item, "deal_type").unwrap_or_else(|| "active_relay".to_string()),
        continent: string_field(source, "continent").or_else(|| string_field(item, "continent")),
        source_name,
        receiver_name,
        receiver_continent: string_field(receiver, "continent")
            .or_else(|| string_field(item, "receiver_continent"))
            .or_else(|| string_field(item, "destination_continent")),
        transferable_gw,
        delivered_mw,
        estimated_mw,
        payload: item.clone(),
    })
}

fn finding_deal(item: &Value) -> Option<EnergyDealDraft> {
    let source_name = string_field(item, "chosen_transmitter")
        .or_else(|| string_field(item, "source_hub"))
        .or_else(|| string_field(item, "source_name"));
    let receiver_name = string_field(item, "chosen_receiver")
        .or_else(|| string_field(item, "receiver_hub"))
        .or_else(|| string_field(item, "receiver_name"));
    let transferable_gw = numeric_field(item, "transferable_gw");
    let delivered_mw = numeric_field(item, "delivered_mw");
    let estimated_mw = numeric_field(item, "estimated_mw");
    if source_name.is_none()
        && receiver_name.is_none()
        && transferable_gw.is_none()
        && delivered_mw.is_none()
        && estimated_mw.is_none()
    {
        return None;
    }

    Some(EnergyDealDraft {
        deal_type: string_field(item, "role").unwrap_or_else(|| "finding".to_string()),
        continent: string_field(item, "continent"),
        source_name,
        receiver_name,
        receiver_continent: string_field(item, "destination_continent"),
        transferable_gw,
        delivered_mw,
        estimated_mw,
        payload: item.clone(),
    })
}

fn receiver_deal(dispatch: &Value) -> Option<EnergyDealDraft> {
    Some(EnergyDealDraft {
        deal_type: "receiver_dispatch".to_string(),
        continent: None,
        source_name: None,
        receiver_name: string_field(dispatch, "receiver"),
        receiver_continent: None,
        transferable_gw: None,
        delivered_mw: numeric_field(dispatch, "delivered_mw"),
        estimated_mw: numeric_field(dispatch, "dispatched_to_grid_mw"),
        payload: dispatch.clone(),
    })
}

fn event_title(payload: &Value) -> Option<String> {
    payload
        .get("item")
        .and_then(|item| string_field(item, "headline"))
        .or_else(|| string_field(payload, "headline"))
        .or_else(|| string_field(payload, "status"))
}

fn string_field(payload: &Value, key: &str) -> Option<String> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(ToString::to_string)
}

fn numeric_field(payload: &Value, key: &str) -> Option<f64> {
    payload.get(key).and_then(Value::as_f64)
}

fn normalized_limit(limit: usize) -> usize {
    limit.clamp(1, 200)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_db_path(name: &str) -> std::path::PathBuf {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("{name}-{suffix}.sqlite3"))
    }

    #[test]
    fn event_record_derives_type_topic_and_title() {
        let event = json!({
            "type": "finding",
            "topic": "energy",
            "item": {
                "headline": "Route surplus wind",
                "chosen_transmitter": "Dogger Bank",
                "chosen_receiver": "Montreal",
                "delivered_mw": 480.0
            }
        });

        let record = EventRecord::from_payload(7, "2026-06-29T12:00:00Z".to_string(), event);

        assert_eq!(record.id, 7);
        assert_eq!(record.event_type, "finding");
        assert_eq!(record.topic.as_deref(), Some("energy"));
        assert_eq!(record.title.as_deref(), Some("Route surplus wind"));
    }

    #[test]
    fn energy_route_payload_extracts_deals() {
        let event = json!({
            "type": "energy",
            "continents": [
                {
                    "continent": "Asia",
                    "source_name": "Tengger Desert Solar Park export node",
                    "receiver": {
                        "name": "Ashburn/Northern Virginia data center battery receiver",
                        "continent": "North America"
                    },
                    "simulation_transferable_gw": 41.25
                }
            ]
        });

        let deals = extract_energy_deals(&event);

        assert_eq!(deals.len(), 1);
        assert_eq!(deals[0].deal_type, "route_book");
        assert_eq!(deals[0].continent.as_deref(), Some("Asia"));
        assert_eq!(
            deals[0].source_name.as_deref(),
            Some("Tengger Desert Solar Park export node")
        );
        assert_eq!(
            deals[0].receiver_name.as_deref(),
            Some("Ashburn/Northern Virginia data center battery receiver")
        );
        assert_eq!(deals[0].transferable_gw, Some(41.25));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sqlite_store_persists_events_messages_and_energy_deals() {
        let path = temp_db_path("atlas-event-store");
        let store = EventStore::open(&path).expect("open sqlite store");
        let event = json!({
            "type": "energy",
            "continents": [{
                "continent": "Europe",
                "source_name": "Dogger Bank Teesside grid landing export node",
                "receiver": { "name": "Montreal Hydro-Quebec data center battery receiver" },
                "simulation_transferable_gw": 22.5
            }]
        });

        store.record(event);

        let events = store.recent_events(10).await.expect("events history");
        let messages = store.recent_messages(10).await.expect("messages history");
        let deals = store
            .recent_energy_deals(10)
            .await
            .expect("energy deals history");

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, "energy");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].event_type, "energy");
        assert_eq!(deals.len(), 1);
        assert_eq!(
            deals[0].receiver_name.as_deref(),
            Some("Montreal Hydro-Quebec data center battery receiver")
        );

        drop(store);
        let _ = fs::remove_file(path);
    }
}
