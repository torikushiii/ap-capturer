use std::{io::Write, sync::Arc, sync::mpsc};

use serde_json::{Value, json};

use super::*;
use crate::proto::{
    Comprehension, DailyFavorInfo, LaborInfo, MutationGeneInfo, PetBagInfo, PetBaseInfo,
};
use crate::{CoverageStatus, save_json};

#[test]
fn supplied_replay_matches_kibo_rows_and_coverage() -> Result<()> {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/frames-6517.jsonl");
    let fixture: Value =
        serde_json::from_str(include_str!("../../tests/fixtures/kibo-example.json"))?;
    let export = replay_file(&sample)?;
    let actual = serde_json::to_value(&export)?;
    let expected = &fixture["promilia"];

    let mut actual_row = actual["promilia"]["petIndividuals"][0].clone();
    let species = actual_row
        .as_object_mut()
        .expect("row object")
        .remove("species")
        .expect("static species data");
    let aptitude = actual_row
        .as_object_mut()
        .expect("row object")
        .remove("aptitude")
        .expect("aptitude from comprehension");
    assert_eq!(actual_row, expected["petIndividuals"][0]);
    for (stat, grade) in [
        ("hp", "A"),
        ("attack", "B"),
        ("def", "S"),
        ("critRate", "C"),
    ] {
        assert_eq!(aptitude[stat]["grade"], grade, "{stat}");
    }
    assert_eq!(species["nameJp"], "シーロック");
    assert_eq!(species["farmSize"], 2);
    assert_eq!(species["farmRecommended"], false);
    assert_eq!(
        species["workScoreRanges"],
        json!([
            {"workType": 4, "min": 50, "max": 70},
            {"workType": 6, "min": 50, "max": 70}
        ])
    );
    assert_eq!(actual["promilia"]["speciesCounts"], json!({"500098": 1}));
    assert_eq!(
        actual["promilia"]["coverage"]["petIndividuals"],
        expected["coverage"]["petIndividuals"]
    );
    assert_eq!(
        actual["promilia"]["coverage"]["inventoryContainers"]["petIndividuals"],
        expected["coverage"]["inventoryContainers"]["petIndividuals"]
    );
    Ok(())
}

#[test]
fn applies_compressed_upserts_and_deletes_by_uint64_guid() -> Result<()> {
    let mut input = Input::default();
    let first = PetBaseInfo {
        guid: u64::MAX,
        config_id: 500098,
        lv: 63,
        grade: 9290,
        soul_link_level: 4_294_967_297,
        pet_name: " キボ ".as_bytes().to_vec(),
        comprehension: vec![Comprehension {
            value: -7,
            ..Default::default()
        }],
        talent_id: vec![20050310, 42],
        ..Default::default()
    };
    let second = PetBaseInfo {
        guid: 7,
        pet_name: vec![0xff],
        ..first.clone()
    };
    let login = json!({"dir":"s2c","msg_id":5001,"pt":"not decoded"});
    assert!(!input.apply(login.to_string().as_bytes())?);
    assert!(input.apply(&frame(vec![first.clone(), second], vec![], 5, 1))?);
    let initial = serde_json::to_value(input.bag.snapshot())?;
    assert_eq!(initial["promilia"]["speciesCounts"], json!({"500098":2}));
    assert_eq!(
        initial["promilia"]["petIndividuals"][1]["pet_name"],
        json!([255])
    );

    let updated = PetBaseInfo {
        config_id: 500099,
        lv: 64,
        ..first
    };
    assert!(input.apply(&frame(vec![updated], vec![7], 0, 2))?);
    let export = serde_json::to_value(input.bag.snapshot())?;
    let promilia = &export["promilia"];
    let pet = &promilia["petIndividuals"][0];
    assert_eq!(promilia["petIndividuals"].as_array().unwrap().len(), 1);
    assert_eq!(promilia["speciesCounts"], json!({"500099":1}));
    assert_eq!(pet["guid"], "18446744073709551615");
    assert_eq!(pet["lv"], 64);
    assert_eq!(pet["pet_name"], " キボ ");
    assert_eq!(pet["grade"], 9290);
    assert_eq!(pet["soul_link_level"], 4_294_967_297u64);
    assert_eq!(pet["comprehension"][0]["value"], -7);
    assert_eq!(pet["talent_id"], json!([20050310, 42]));
    assert!(pet.get("species").is_none());
    assert_eq!(promilia["coverage"]["petIndividuals"]["firstObservedAt"], 1);
    assert_eq!(promilia["coverage"]["petIndividuals"]["observedAt"], 2);

    let mut bag = Vec::new();
    prost::encoding::uint64::encode(3, &u64::MAX, &mut bag);
    prost::encoding::uint64::encode(3, &101, &mut bag);
    assert!(input.apply(&bag_frame(bag, 0, 3))?);
    assert_eq!(input.bag.snapshot().promilia.pet_individuals.len(), 1);

    let mut bag = Vec::new();
    prost::encoding::uint64::encode(2, &u64::MAX, &mut bag);
    assert!(input.apply(&bag_frame(bag, 0, 4))?);
    assert!(input.bag.snapshot().promilia.pet_individuals.is_empty());
    Ok(())
}

#[test]
fn exports_labor_scores_and_species_ranges() -> Result<()> {
    let mut input = Input::default();
    let pet = PetBaseInfo {
        guid: 42,
        config_id: 500098,
        labor_infos: vec![LaborInfo {
            labor_id: 4,
            labor_grade: 55,
            upper_labor_grade: 7,
            labor_exp: 9,
        }],
        daily_favor_val: Some(DailyFavorInfo {
            source_type: 2,
            favor_val: 11,
        }),
        mutation_info: Some(MutationGeneInfo {
            pos: 1,
            gene_id: 533010,
        }),
        favor_val: 13,
        work_build: 7704,
        ..Default::default()
    };
    assert!(input.apply(&frame(vec![pet], vec![], 0, 3))?);
    let export = serde_json::to_value(input.bag.snapshot())?;
    let row = &export["promilia"]["petIndividuals"][0];
    assert_eq!(row["labor_infos"][0]["labor_id"], 4);
    assert_eq!(row["labor_infos"][0]["labor_grade"], 55);
    assert_eq!(row["labor_infos"][0]["upper_labor_grade"], 7);
    assert_eq!(row["labor_infos"][0]["labor_exp"], 9);
    assert_eq!(row["daily_favor_val"]["source_type"], 2);
    assert_eq!(row["daily_favor_val"]["favor_val"], 11);
    assert_eq!(row["mutation_info"]["pos"], 1);
    assert_eq!(row["mutation_info"]["gene_id"], 533010);
    assert_eq!(row["favor_val"], 13);
    assert_eq!(row["work_build"], 7704);
    assert_eq!(row["species"]["nameJp"], "シーロック");
    assert_eq!(row["species"]["workScoreRanges"][0]["min"], 50);
    Ok(())
}

#[test]
fn tracks_working_kibos_announced_by_home_sync() -> Result<()> {
    let mut input = Input::default();
    let pet = |guid| PetBaseInfo {
        guid,
        config_id: 500098,
        ..Default::default()
    };
    assert!(input.apply(&frame(vec![pet(1), pet(2)], vec![], 0, 1))?);
    let summary = input.bag.snapshot().summary();
    assert_eq!(summary, "2 Kibos received.");

    let mut delta = Vec::new();
    prost::encoding::bytes::encode(5, &vec![0x08, 0x01], &mut delta);
    assert!(!input.apply(&home_frame(delta, 0))?);

    let mut working = Vec::new();
    prost::encoding::bytes::encode(1, &vec![0x08, 0x04], &mut working);
    for guid in [2u64, 3, 4] {
        prost::encoding::uint64::encode(2, &guid, &mut working);
    }
    let mut body = Vec::new();
    prost::encoding::bytes::encode(5, &vec![0x08, 0x01], &mut body);
    prost::encoding::bytes::encode(11, &working, &mut body);
    assert!(input.apply(&home_frame(body, LZ4_COMPRESSED))?);

    let export = input.bag.snapshot();
    let coverage = export
        .promilia
        .coverage
        .pet_individuals
        .working_pets
        .as_ref();
    assert_eq!(coverage.map(|c| (c.expected, c.received)), Some((3, 1)));
    assert_eq!(coverage.unwrap().pending_guids, ["3", "4"]);
    assert!(export.summary().contains("Waiting for 2 of 3"));

    let mut hub = Vec::new();
    prost::encoding::bytes::encode(1, &vec![0x08, 0x04], &mut hub);
    let mut body = Vec::new();
    prost::encoding::bytes::encode(11, &hub, &mut body);
    assert!(!input.apply(&home_frame(body, 0))?);
    assert!(
        input
            .bag
            .snapshot()
            .summary()
            .contains("Waiting for 2 of 3")
    );

    assert!(input.apply(&frame(vec![pet(3)], vec![4], 0, 2))?);
    let export = input.bag.snapshot();
    let coverage = export
        .promilia
        .coverage
        .pet_individuals
        .working_pets
        .unwrap();
    assert!(coverage.pending_guids.is_empty());
    assert_eq!(coverage.expected, 2);
    let json = serde_json::to_value(input.bag.snapshot())?;
    assert_eq!(
        json["promilia"]["coverage"]["petIndividuals"]["workingPets"],
        json!({"expected": 2, "received": 2, "pendingGuids": []})
    );
    Ok(())
}

fn home_frame(body: Vec<u8>, flags: u8) -> Vec<u8> {
    let body = if flags & LZ4_COMPRESSED != 0 {
        block::compress(&body)
    } else {
        body
    };
    let frame = json!({"ts":0,"dir":"s2c","msg_id":6102,"flags":flags,"pt":hex::encode(body)});
    format!("{frame}\n").into_bytes()
}

#[test]
fn live_export_overwrites_without_a_source_path() -> Result<()> {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/frames-6517.jsonl");
    let export = replay_file(&sample)?;
    let directory = tempfile::tempdir()?;
    let output = directory.path().join("kibo.json");
    std::fs::write(&output, b"old")?;
    save_json(&export, &output, None)?;
    let written: Value = serde_json::from_reader(File::open(&output)?)?;
    assert_eq!(written["promilia"]["speciesCounts"], json!({"500098":1}));
    Ok(())
}

#[test]
fn follows_partial_lines_and_exports_updated_bag() -> Result<()> {
    let mut source = tempfile::NamedTempFile::new()?;
    let addition = frame(
        vec![PetBaseInfo {
            guid: 11,
            config_id: 500098,
            lv: 63,
            ..Default::default()
        }],
        vec![],
        0,
        1,
    );
    let (first, rest) = addition.split_at(addition.len() / 2);
    source.write_all(first)?;
    source.flush()?;

    let path = source.path().to_owned();
    let (sender, receiver) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = Arc::clone(&stop);
    let worker = thread::spawn(move || {
        follow_file(&path, &cancel, |export| {
            sender.send(export).context("test receiver closed")
        })
    });

    let timeout = Duration::from_secs(10);
    let mut check = || -> Result<()> {
        let empty = receiver.recv_timeout(timeout)?;
        assert_eq!(
            empty.promilia.coverage.pet_individuals.status,
            CoverageStatus::Unobserved
        );
        source.write_all(rest)?;
        source.flush()?;
        let export = receiver.recv_timeout(timeout)?;
        assert_eq!(export.promilia.pet_individuals[0].pet.lv, 63);

        let directory = tempfile::tempdir()?;
        let output = directory.path().join("export.json");
        assert!(save_json(&export, source.path(), Some(source.path())).is_err());
        save_json(&export, &output, Some(source.path()))?;
        assert_eq!(
            serde_json::from_reader::<_, Value>(File::open(&output)?)?["promilia"]["speciesCounts"],
            json!({"500098":1})
        );

        source.write_all(&frame(vec![], vec![11], 4, 2))?;
        source.flush()?;
        let export = receiver.recv_timeout(timeout)?;
        assert!(export.promilia.pet_individuals.is_empty());
        assert!(export.promilia.species_counts.is_empty());
        save_json(&export, &output, Some(source.path()))?;
        assert_eq!(
            serde_json::from_reader::<_, Value>(File::open(&output)?)?["promilia"]["speciesCounts"],
            json!({})
        );
        Ok(())
    };
    let result = check();
    stop.store(true, Ordering::Relaxed);
    let followed = worker.join().expect("live reader panicked");
    result?;
    followed?;
    Ok(())
}

fn frame(pets: Vec<PetBaseInfo>, deleted_guids: Vec<u64>, flags: u8, timestamp: u64) -> Vec<u8> {
    bag_frame(
        PetBagInfo {
            pets,
            deleted_guids,
        }
        .encode_to_vec(),
        flags,
        timestamp,
    )
}

fn bag_frame(bag: Vec<u8>, flags: u8, timestamp: u64) -> Vec<u8> {
    let mut body = Vec::new();
    prost::encoding::bytes::encode(1, &bag, &mut body);
    if flags & LZ4_COMPRESSED != 0 {
        body = block::compress(&body);
    }
    let frame =
        json!({"ts":timestamp,"dir":"s2c","msg_id":6517,"flags":flags,"pt":hex::encode(body)});
    format!("{frame}\n").into_bytes()
}
