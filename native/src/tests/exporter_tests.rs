use super::{assert_valid_json_structure, TempDir};
use crate::exporter;
use crate::model::{ChunkRecord, NearestBlock, ScanRecord};
use std::collections::BTreeMap;
use std::fs;

#[test]
fn exporter_json_and_csv_escaping_disk_write_and_invalid_format() {
    let tmp = TempDir::new("export");
    let nested = tmp.path().join("nivel1").join("exports");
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

    // Formato vacío cae a JSON y crea subdirectorios anidados
    let json_path = exporter::export_record(&rec, "", &nested).unwrap();
    assert_eq!(json_path.file_name().unwrap(), "exp001-blocks.json");
    let json = fs::read_to_string(&json_path).unwrap();
    assert_valid_json_structure(&json);
    assert!(json.contains(r#""target":"mat\"quote\\slash\nline\ttab\u0007bell""#));
    assert!(json.contains(r#""worlds":["world,1","world\"2"]"#));
    assert!(json.contains(r#""entityTotals":{"MOB\"A":2}"#));
    assert!(json.contains(r#""tileTotals":{"TILE\\B":1}"#));
    assert!(json.contains(r#""nearest":{"world":"world,1","x":1,"y":64,"z":-2}"#));
    assert!(json.contains(
        r#""chunks":[{"world":"world,1","chunkX":0,"chunkZ":0,"count":2,"score":4.50,"entities":1,"tiles":2,"hoppers":1,"spawners":0},{"world":"world\"2","chunkX":-1,"chunkZ":3,"count":1,"score":0.00,"entities":0,"tiles":0,"hoppers":0,"spawners":0}]"#
    ));

    // CSV case-insensitive ("CSV")
    let csv_path = exporter::export_record(&rec, "CSV", &nested).unwrap();
    assert_eq!(csv_path.file_name().unwrap(), "exp001-blocks.csv");
    let csv = fs::read_to_string(&csv_path).unwrap();
    let csv_lines: Vec<&str> = csv.lines().collect();
    assert_eq!(
        csv_lines[0],
        "world,chunkX,chunkZ,count,score,entities,tiles,hoppers,spawners"
    );
    assert_eq!(csv_lines[1], "\"world,1\",0,0,2,4.50,1,2,1,0");
    assert_eq!(csv_lines[2], "\"world\"\"2\",-1,3,1,0.00,0,0,0,0");

    assert!(exporter::export_record(&rec, "xml", &nested).is_err());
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
fn exporter_csv_exports_containers_findings_and_neutralizes_formula_injection() {
    use crate::model::{ContainerHit, HealthFinding};

    let items_rec = ScanRecord {
        scan_id: "itmcsv".into(),
        scan_type: "players".into(),
        containers: vec![ContainerHit {
            world: "world".into(),
            cx: 0,
            cz: 0,
            x: 8,
            y: -60,
            z: 8,
            kind: "=CMD|' /C calc'!A0".into(),
            count: 10,
            nested_count: 5,
        }],
        ..Default::default()
    };
    let items_csv = exporter::to_csv(&items_rec);
    assert!(items_csv.starts_with("world,chunkX,chunkZ,x,y,z,kind,count,nestedCount\n"), "{items_csv}");
    assert!(items_csv.contains("'=CMD|' /C calc'!A0"), "{items_csv}");

    let audit_rec = ScanRecord {
        scan_id: "audcsv".into(),
        scan_type: "audit".into(),
        findings: vec![HealthFinding {
            severity: "CRITICAL".into(),
            category: "banned_item".into(),
            world: "+badworld".into(),
            cx: 1,
            cz: 2,
            x: Some(16),
            y: Some(64),
            z: Some(32),
            nbt_bytes: 0,
            risk_score: 200.0,
            detail: "@evil,detail".into(),
        }],
        ..Default::default()
    };
    let audit_csv = exporter::to_csv(&audit_rec);
    assert!(
        audit_csv.starts_with("severity,category,world,chunkX,chunkZ,x,y,z,nbtBytes,riskScore,detail\n"),
        "{audit_csv}"
    );
    assert!(audit_csv.contains("'+badworld"), "{audit_csv}");
    assert!(audit_csv.contains("\"'@evil,detail\""), "{audit_csv}");
}
