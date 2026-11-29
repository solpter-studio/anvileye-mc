use super::{assert_valid_json_structure, TempDir};
use crate::exporter;
use crate::model::{ChunkRecord, NearestBlock, ScanRecord};
use std::collections::BTreeMap;
use std::fs;

#[test]
fn exporter_json_and_csv_escaping_disk_write_and_invalid_format() {
    let tmp = TempDir::new("export");
    let rec = ScanRecord {
        scan_id: "exp001".into(),
        scan_type: "blocks".into(),
        target_label: "mat\"quote\\slash\nline\ttab\x07bell".into(),
        timestamp_ms: 42,
        worlds: vec!["world,1".into(), "world\"2".into()],
        radius: 2,
        chunks_scanned: 2,
        total: 3,
        nearest: Some(NearestBlock {
            world: "world,1".into(),
            x: 1,
            y: 64,
            z: -2,
            distance: 2.24,
        }),
        entity_totals: BTreeMap::from([("MOB\"A".into(), 2)]),
        tile_totals: BTreeMap::from([("TILE\\B".into(), 1)]),
        chunks: vec![
            ChunkRecord {
                world: "world,1".into(),
                x: 0,
                z: 0,
                count: 2,
                score: 4.5,
                entities: 1,
                tiles: 2,
                hoppers: 1,
                spawners: 0,
            },
            ChunkRecord {
                world: "world\"2".into(),
                x: -1,
                z: 3,
                count: 1,
                score: 0.0,
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let json_path = exporter::export_record(&rec, "json", tmp.path()).unwrap();
    assert_eq!(json_path.file_name().unwrap(), "exp001-blocks.json");
    let json = fs::read_to_string(&json_path).unwrap();
    assert!(
        json.starts_with('{') && json.ends_with('}'),
        "JSON no cerrado: {json}"
    );
    assert_valid_json_structure(&json);
    assert!(json.contains(r#""target":"mat\"quote\\slash\nline\ttab\u0007bell""#));
    assert!(json.contains(r#""worlds":["world,1","world\"2"]"#));
    assert!(json.contains(r#""entityTotals":{"MOB\"A":2}"#));
    assert!(json.contains(r#""tileTotals":{"TILE\\B":1}"#));
    assert!(json.contains(r#""nearest":{"world":"world,1","x":1,"y":64,"z":-2}"#));
    assert!(json.contains(
        r#""chunks":[{"world":"world,1","chunkX":0,"chunkZ":0,"count":2,"score":4.50,"entities":1,"tiles":2,"hoppers":1,"spawners":0},{"world":"world\"2","chunkX":-1,"chunkZ":3,"count":1,"score":0.00,"entities":0,"tiles":0,"hoppers":0,"spawners":0}]"#
    ));

    let csv_path = exporter::export_record(&rec, "csv", tmp.path()).unwrap();
    assert_eq!(csv_path.file_name().unwrap(), "exp001-blocks.csv");
    let csv = fs::read_to_string(&csv_path).unwrap();
    let csv_lines: Vec<&str> = csv.lines().collect();
    assert_eq!(
        csv_lines[0],
        "world,chunkX,chunkZ,count,score,entities,tiles,hoppers,spawners"
    );
    assert_eq!(csv_lines[1], "\"world,1\",0,0,2,4.50,1,2,1,0");
    assert_eq!(csv_lines[2], "\"world\"\"2\",-1,3,1,0.00,0,0,0,0");

    assert!(exporter::export_record(&rec, "xml", tmp.path()).is_err());
}

#[test]
fn exporter_empty_format_defaults_to_json_and_uppercase_csv() {
    let tmp = TempDir::new("export-fmt");
    let rec = ScanRecord {
        scan_id: "fmt001".into(),
        scan_type: "lag".into(),
        worlds: vec!["world".into()],
        ..Default::default()
    };

    let def_path = exporter::export_record(&rec, "", tmp.path()).unwrap();
    assert_eq!(def_path.file_name().unwrap(), "fmt001-lag.json");
    assert_valid_json_structure(&fs::read_to_string(&def_path).unwrap());

    let csv_path = exporter::export_record(&rec, "CSV", tmp.path()).unwrap();
    assert_eq!(csv_path.file_name().unwrap(), "fmt001-lag.csv");
    assert!(fs::read_to_string(&csv_path)
        .unwrap()
        .starts_with("world,chunkX,chunkZ,"));
}

#[test]
fn exporter_to_json_null_nearest_empty_chunks_and_empty_maps() {
    let rec = ScanRecord {
        scan_id: "empty01".into(),
        scan_type: "entities".into(),
        target_label: "all".into(),
        worlds: vec![],
        nearest: None,
        entity_totals: BTreeMap::new(),
        tile_totals: BTreeMap::new(),
        chunks: vec![],
        ..Default::default()
    };

    let json = exporter::to_json(&rec);
    assert_valid_json_structure(&json);
    assert!(json.contains("\"nearest\":null"));
    assert!(json.contains("\"entityTotals\":{}"));
    assert!(json.contains("\"tileTotals\":{}"));
    assert!(json.contains("\"chunks\":[]"));
    assert!(json.contains("\"worlds\":[]"));
}

#[test]
fn exporter_to_csv_quotes_newlines_carriage_returns_and_quotes_rfc4180() {
    let rec = ScanRecord {
        scan_id: "csvrfc".into(),
        scan_type: "lag".into(),
        chunks: vec![
            ChunkRecord {
                world: "line1\nline2".into(),
                x: 1,
                z: 2,
                score: 3.5,
                ..Default::default()
            },
            ChunkRecord {
                world: "cr\r\"quoted\"".into(),
                x: -3,
                z: 4,
                score: 0.0,
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let csv = exporter::to_csv(&rec);
    assert!(csv.contains("\"line1\nline2\",1,2,0,3.50,0,0,0,0\n"), "{csv}");
    assert!(
        csv.contains("\"cr\r\"\"quoted\"\"\",-3,4,0,0.00,0,0,0,0\n"),
        "{csv}"
    );
}

#[test]
fn exporter_creates_nested_missing_subdirectories() {
    let tmp = TempDir::new("export-nested");
    let nested = tmp.path().join("nivel1").join("nivel2").join("exports");
    assert!(!nested.exists());

    let rec = ScanRecord {
        scan_id: "nest01".into(),
        scan_type: "blocks".into(),
        worlds: vec!["world".into()],
        ..Default::default()
    };
    let written = exporter::export_record(&rec, "json", &nested).unwrap();
    assert!(nested.is_dir());
    assert!(written.is_file());
    assert_valid_json_structure(&fs::read_to_string(written).unwrap());
}
