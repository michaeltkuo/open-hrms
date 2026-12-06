//! Test helpers shared by every module's tests.
use hrms_core::auth::{AccessRole, Actor};

use crate::Store;
use crate::users::{
    Bootstrap, NewUser, authenticate, create_token, create_user, init_organization,
};

/// Creates an organization with an owner. Use `owner(&store).await` for the actor.
pub async fn bootstrap(store: &Store) -> Bootstrap {
    // Emails are unique across organizations, so each bootstrap gets its own owner email.
    init_organization(
        store,
        "Test Org",
        NewUser {
            email: format!("owner-{}@test.dev", hrms_core::ids::new_id()),
            display_name: "Owner".into(),
            password: None,
            roles: vec![],
            worker_id: None,
        },
    )
    .await
    .unwrap()
}

/// A fresh in-memory store plus its owner actor.
pub async fn setup() -> (Store, Actor) {
    let store = Store::memory().await.unwrap();
    let b = bootstrap(&store).await;
    let actor = authenticate(&store, &b.token).await.unwrap();
    (store, actor)
}

/// Another user in the same organization with the given access roles.
pub async fn actor_with(store: &Store, owner: &Actor, roles: &[AccessRole]) -> Actor {
    let n = hrms_core::ids::new_id();
    let u = create_user(
        store,
        owner,
        NewUser {
            email: format!("{n}@test.dev"),
            display_name: "Someone".into(),
            password: None,
            roles: roles.to_vec(),
            worker_id: None,
        },
    )
    .await
    .unwrap();
    let t = create_token(store, owner, u.id, "test", hrms_core::auth::ActorType::User)
        .await
        .unwrap();
    authenticate(store, &t).await.unwrap()
}
