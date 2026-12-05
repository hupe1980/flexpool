//! A node of the core's group: its replica of the journal (factlog's Raft backend), its role, and
//! the core it drives.
//!
//! Election and fencing are factlog's (D6): a node leads while a quorum acknowledged it within its
//! lease, and the followers honour that lease before they vote, so a leader cut off from its group
//! stops leading before another can be elected. Only a node that
//! leads fetches plans, appends, reports and takes a manual setpoint (034-rt-failover/SR-002);
//! every node applies what the group committed (034-rt-failover/SR-003).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use factlog::raft::{RaftJournal, Transport};

use crate::cluster::Cluster;
use crate::core::{Core, CoreConfig, ManualError};

/// How often the leader tells its followers it is alive.
pub const HEARTBEAT: Duration = Duration::from_millis(250);
/// How long a follower waits for the leader before it stands: tolerant of a WAN between sites, far
/// inside the 20 s IT-MinAnf A03 allows for the switchover.
pub const ELECTION: (Duration, Duration) =
    (Duration::from_millis(1_000), Duration::from_millis(2_000));
/// How long an append waits to be committed.
pub const APPEND_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a change of the voters may take: a new node catches up as a learner first.
pub const MEMBERSHIP_TIMEOUT: Duration = Duration::from_secs(60);

/// The shared core.
pub type Shared = Arc<Mutex<Core>>;

fn lock(core: &Shared) -> MutexGuard<'_, Core> {
    core.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One node: the group's journal and the core.
pub struct Node {
    core: Shared,
    journal: Arc<RaftJournal>,
    cluster: Cluster,
    /// A change of the voters is under way.
    changing: Arc<AtomicBool>,
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Node")
            .field("node", &self.cluster.node)
            .field("voters", &self.cluster.voters.len())
            .finish_non_exhaustive()
    }
}

impl Node {
    /// Opens the node: its replica of the journal in `c.journal_dir`, signed with the group key;
    /// the founder forms the group on its first start; the core applies what is committed.
    ///
    /// # Errors
    /// The journal or the archive cannot be opened.
    pub async fn open<T: Transport>(
        c: CoreConfig,
        cluster: Cluster,
        transport: T,
    ) -> Result<Arc<Self>, String> {
        let dir = c.journal_dir.clone();
        let journal = RaftJournal::options()
            .timing(HEARTBEAT, ELECTION)
            .append_timeout(APPEND_TIMEOUT)
            .sign_with(c.signing_key.clone())
            .open(cluster.node, &dir, transport)
            .await
            .map_err(|e| format!("journal {}: {e}", dir.display()))?;
        if cluster.node == cluster.founder() {
            // Once; a formed group says so, and that is fine.
            if let Err(e) = journal.initialize(cluster.voters.clone()).await {
                tracing::debug!(error = %e, "the group is formed already");
            }
        }
        let core = Core::open(c, cluster.node, cluster.voters.len(), journal.journal_dir())?;
        let node = Arc::new(Self {
            core: Arc::new(Mutex::new(core)),
            journal,
            cluster,
            changing: Arc::new(AtomicBool::new(false)),
        });
        node.apply();
        Ok(node)
    }

    /// The core.
    #[must_use]
    pub const fn core(&self) -> &Shared {
        &self.core
    }

    /// This node's replica of the journal.
    #[must_use]
    pub const fn journal(&self) -> &Arc<RaftJournal> {
        &self.journal
    }

    /// This node and its group.
    #[must_use]
    pub const fn cluster(&self) -> &Cluster {
        &self.cluster
    }

    /// Whether this node leads now, with its lease.
    #[must_use]
    pub fn leading(&self) -> bool {
        self.journal.is_leader()
    }

    /// Reads the role and the voters and tells the core; a node that has just come to lead
    /// journals it. The leader makes the voters those `cluster.peers` names, in the background:
    /// replacing a dead node is a person's edit of every node's configuration.
    pub fn observe(&self) -> bool {
        let status = self.journal.status();
        let reachable = status.spare().map(|s| s + status.voters.len() / 2 + 1);
        let configured: Vec<u64> = self.cluster.voters.iter().map(|(id, _)| *id).collect();
        let group: Vec<u64> = status.voters.iter().copied().collect();
        {
            let mut core = lock(&self.core);
            if core.set_role(status.leading, status.leader, reachable) {
                tracing::info!(
                    node = self.cluster.node,
                    term = status.term,
                    "this node leads"
                );
            }
            core.set_group(configured.clone(), group.clone());
        }
        if status.leading
            && !group.is_empty()
            && group != configured
            && !self.changing.swap(true, Ordering::SeqCst)
        {
            let journal = Arc::clone(&self.journal);
            let voters = self.cluster.voters.clone();
            let changing = Arc::clone(&self.changing);
            tokio::spawn(async move {
                match journal.set_voters(voters, MEMBERSHIP_TIMEOUT).await {
                    Ok(()) => tracing::info!(voters = ?configured, "the group's voters changed"),
                    Err(e) => {
                        tracing::warn!(error = %e, voters = ?configured, "the voters did not change yet");
                    }
                }
                changing.store(false, Ordering::SeqCst);
            });
        }
        status.leading
    }

    /// Applies what the group committed and this node has not applied yet.
    pub fn apply(&self) {
        let mut core = lock(&self.core);
        match self.journal.records_after(core.applied()) {
            Ok(records) => core.apply(&records, self.journal.head()),
            Err(e) => tracing::warn!(error = %e, "the journal replica cannot be read"),
        }
    }

    /// Appends the core's facts while this node leads (a standby's are its own view, already the
    /// leader's), then applies what was committed.
    pub async fn settle(&self) {
        let facts = lock(&self.core).take_facts();
        if !facts.is_empty()
            && self.journal.is_leader()
            && let Err(e) = self.journal.append_all(facts).await
        {
            tracing::warn!(error = %e, "facts were not journaled: the lease was lost");
        }
        self.apply();
    }

    /// One step of the loop: the role, what was committed, every second up to `t`, the facts.
    ///
    /// A node that has just come to lead first journals that it took over (034-rt-failover/FR-005):
    /// the append returns once every earlier record is applied here too.
    pub async fn step_to(&self, t: i64) {
        let was = lock(&self.core).leading();
        if self.observe() && !was {
            self.settle().await;
        }
        self.apply();
        lock(&self.core).run_to(t);
        self.settle().await;
    }

    async fn journal_one(&self, fact: factlog::Fact) -> Result<(), ManualError> {
        self.journal
            .append(fact)
            .await
            .map_err(|_| ManualError::NotJournaled)?;
        self.apply();
        Ok(())
    }

    fn leader_only(&self) -> Result<(), ManualError> {
        if self.journal.is_leader() {
            Ok(())
        } else {
            Err(ManualError::Standby(
                self.journal.leader().filter(|l| *l != self.cluster.node),
            ))
        }
    }

    /// A person's manual setpoint: taken only by the leader, journaled, then applied
    /// (034-rt-failover/SR-005).
    ///
    /// # Errors
    /// Why it is refused.
    pub async fn set_manual(
        &self,
        group: &str,
        mw: f64,
        by: &str,
        reason: &str,
    ) -> Result<(), ManualError> {
        self.leader_only()?;
        let fact = lock(&self.core).manual(group, mw, by, reason)?;
        self.journal_one(fact).await
    }

    /// A person's end of a manual setpoint.
    ///
    /// # Errors
    /// Why it is refused.
    pub async fn end_manual(&self, group: &str, by: &str) -> Result<(), ManualError> {
        self.leader_only()?;
        let fact = lock(&self.core).end(group, by)?;
        self.journal_one(fact).await
    }

    /// Stops the node; its directory keeps what it needs to rejoin.
    pub async fn shutdown(&self) {
        if let Err(e) = self.journal.shutdown().await {
            tracing::warn!(error = %e, "the journal did not stop cleanly");
        }
    }
}
