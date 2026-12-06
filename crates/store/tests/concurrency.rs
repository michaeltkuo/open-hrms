//! WP-110: parallel writers against a real (file-backed, WAL) database never fail.
use hrms_core::organization::{Address, NewLegalEmployer};
use hrms_store::Store;
use hrms_store::crypto::Crypto;
use hrms_store::users::{NewUser, authenticate, init_organization};

fn addr() -> Address {
    Address {
        line1: "1 Main St".into(),
        line2: None,
        city: "Tampa".into(),
        state: "FL".into(),
        postal_code: "33602".into(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixteen_parallel_writers_all_succeed() {
    let dir = std::env::temp_dir().join(format!("hrms-conc-{}", hrms_core::ids::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(&dir.join("hrms.db"), Crypto::random())
        .await
        .unwrap();
    let b = init_organization(
        &store,
        "Conc",
        NewUser {
            email: "o@conc.dev".into(),
            display_name: "O".into(),
            password: None,
            roles: vec![],
            worker_id: None,
        },
    )
    .await
    .unwrap();
    let actor = authenticate(&store, &b.token).await.unwrap();

    let mut handles = Vec::new();
    for i in 0..16 {
        let (store, actor) = (store.clone(), actor.clone());
        handles.push(tokio::spawn(async move {
            for j in 0..5 {
                hrms_store::organization::create_legal_employer(
                    &store,
                    &actor,
                    NewLegalEmployer {
                        name: format!("Employer {i}-{j}"),
                        ein: None,
                        address: addr(),
                    },
                )
                .await?;
            }
            Ok::<_, hrms_core::Error>(())
        }));
    }
    for h in handles {
        h.await
            .unwrap()
            .expect("no write may fail under concurrency");
    }
    let all = hrms_store::organization::list_legal_employers(&store, &actor)
        .await
        .unwrap();
    assert_eq!(all.len(), 80);

    // Worker creation reads (reference checks) before it writes: the case that failed
    // with SQLITE_BUSY_SNAPSHOT under deferred transactions.
    let employer = all[0].id;
    let mut handles = Vec::new();
    for i in 0..16 {
        let (store, actor) = (store.clone(), actor.clone());
        handles.push(tokio::spawn(async move {
            for j in 0..5 {
                let input: hrms_core::workers::NewWorker =
                    serde_json::from_value(serde_json::json!({
                        "legal_first_name": format!("W{i}"),
                        "legal_last_name": format!("L{j}"),
                        "worker_type": "employee",
                        "flsa_status": "non_exempt",
                        "legal_employer_id": employer,
                    }))
                    .unwrap();
                hrms_store::workers::create_worker(&store, &actor, input).await?;
            }
            Ok::<_, hrms_core::Error>(())
        }));
    }
    for h in handles {
        h.await
            .unwrap()
            .expect("no worker write may fail under concurrency");
    }
    let _ = std::fs::remove_dir_all(dir);
}
