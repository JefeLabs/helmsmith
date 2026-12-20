//! The isolation of an agent's work: the container engine and the agent
//! image, the sandbox tools and their settings, and what a sandboxed turn's
//! record keeps. With the records' rows and their routes.

pub mod agent_reads;
pub mod engine;
pub mod sandbox;

/// The sandbox records' rows in the daemon's state database.
pub mod rows {
    pub mod sandbox_records;
}

/// The agent image's and the sandbox records' routes.
pub mod routes {
    pub mod container_image;
    pub mod sandbox_records;
}
