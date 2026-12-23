//! Every recorded flight path and player position of one capture in a compact form, so the page
//! can animate the game itself instead of asking for a snapshot per frame. Launch times and fates
//! come from `/api/game-stats`; the two join on the `shot_fin` sequence.
use super::{BTreeMap, Point, Value, json, open_database, params, required_id};
use std::path::PathBuf;

/// Coordinates are sent as `(value + OFFSET) * SCALE` in 16 bits: 0.05 units over the battlefield
/// and upstream's 500-unit margin around it.
const OFFSET: f64 = 600.0;
const SCALE: f64 = 20.0;

fn quantise(value: f32) -> [u8; 2] {
    // `as` saturates, so a point beyond the margin stays at its edge.
    (((f64::from(value) + OFFSET) * SCALE).round() as u16).to_le_bytes()
}

/// `GET /api/replay?id=`: `paths` rows `[fin_seq, end_ms, player, first point, points]` into the
/// `points` array (base64 little-endian u16 x, y pairs, one per simulation tick), and `positions`
/// rows `[ms, player, x, y]` (null coordinates: the player left). Times are Unix ms.
pub fn replay_request(path: &PathBuf, parameters: &BTreeMap<&str, &str>) -> Result<Value, String> {
    let capture_id = required_id(parameters, "id")?;
    let connection = open_database(path)?;
    replay(&connection, capture_id)
}

fn replay(connection: &rusqlite::Connection, capture_id: i64) -> Result<Value, String> {
    let mut statement = connection
        .prepare(
            "SELECT sequence, timestamp_unix_ms, event_type, json_extract(event_json,'$.event.player_id'),
                    json_extract(event_json,'$.event.x'), json_extract(event_json,'$.event.y'),
                    json_extract(event_json,'$.event.points')
             FROM events WHERE capture_id=?1 AND direction='inbound'
               AND event_type IN ('player_position','player_leave','shot_fin') ORDER BY sequence",
        )
        .map_err(|error| error.to_string())?;
    let mut rows = statement
        .query(params![capture_id])
        .map_err(|error| error.to_string())?;
    let (mut bytes, mut count) = (Vec::new(), 0);
    let (mut paths, mut positions) = (Vec::new(), Vec::new());
    while let Some(row) = rows.next().map_err(|error| error.to_string())? {
        let read = || -> rusqlite::Result<_> {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<f64>>(4)?,
                row.get::<_, Option<f64>>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        };
        let (sequence, ms, kind, player, x, y, points) =
            read().map_err(|error| error.to_string())?;
        if kind != "shot_fin" {
            positions.push(json!([ms, player, x, y]));
            continue;
        }
        let points: Vec<Point> = points
            .map(|text| serde_json::from_str(&text))
            .transpose()
            .map_err(|error| format!("event {sequence}: {error}"))?
            .unwrap_or_default();
        paths.push(json!([sequence, ms, player, count, points.len()]));
        count += points.len();
        for point in &points {
            bytes.extend(quantise(point.x));
            bytes.extend(quantise(point.y));
        }
    }
    Ok(json!({
        "capture_id": capture_id,
        "offset": OFFSET,
        "scale": SCALE,
        "points": super::base64(&bytes),
        "paths": paths,
        "positions": positions,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_quantised_and_index_into_one_point_array() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                r#"CREATE TABLE events (capture_id INTEGER, sequence INTEGER, timestamp_unix_ms INTEGER,
                     direction TEXT, event_type TEXT, event_json TEXT);
                   INSERT INTO events VALUES
                     (1,1,100,'inbound','player_position','{"event":{"player_id":4,"x":10.5,"y":20}}'),
                     (1,2,200,'inbound','shot_fin','{"event":{"player_id":4,"points":[{"x":-600,"y":0}]}}'),
                     (1,3,300,'inbound','shot_fin','{"event":{"player_id":5,"points":[{"x":1,"y":2},{"x":3,"y":4}]}}'),
                     (1,4,400,'inbound','player_leave','{"event":{"player_id":4}}'),
                     (2,1,100,'inbound','player_leave','{"event":{"player_id":9}}');"#,
            )
            .unwrap();
        let replay = replay(&connection, 1).unwrap();
        assert_eq!(
            replay["paths"],
            json!([[2, 200, 4, 0, 1], [3, 300, 5, 1, 2]])
        );
        assert_eq!(
            replay["positions"],
            json!([[100, 4, 10.5, 20.0], [400, 4, null, null]])
        );
        // Three points of two 16-bit coordinates: 12 bytes, 16 base64 characters.
        assert_eq!(replay["points"].as_str().unwrap().len(), 16);
        assert_eq!(quantise(-600.0), [0, 0]);
        assert_eq!(quantise(1.0), 12_020u16.to_le_bytes());
        assert_eq!(quantise(-900.0), [0, 0]);
    }
}
