//! All ids are UUID v7 (time-ordered), stored as TEXT.
use uuid::Uuid;

pub fn new_id() -> Uuid {
    Uuid::now_v7()
}
