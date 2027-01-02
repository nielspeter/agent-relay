//! Messages live in the database. Each query returns only the rows it needs.
use crate::{
    core::{Message, RETENTION, Status, now},
    store::{Arg, Row, Store},
};
use anyhow::{Result, ensure};
use std::{collections::BTreeSet, rc::Rc};

pub const COLUMNS: &str = "seq, status, fetched, alert, original_sessions, message";

#[derive(Clone, Debug, PartialEq)]
pub struct Mail {
    seq: i64,
    pub message: Message,
    pub status: Status,
    pub fetched: bool,
    // Pin an accepted recovered answer to its original pair locally. Never
    // change the live endpoints on the wire or trust a peer-supplied override.
    original_sessions: Option<(String, String)>,
    // When to tell the local sender that this message failed.
    pub alert: Option<u64>,
}

impl Mail {
    pub fn new(
        message: Message,
        status: Status,
        original_sessions: Option<(String, String)>,
    ) -> Self {
        Self {
            seq: 0,
            message,
            status,
            fetched: false,
            original_sessions,
            alert: None,
        }
    }

    /// Read a row that starts with `COLUMNS`.
    pub fn read(row: &Row) -> Result<Self> {
        let sessions = row.maybe(4)?;
        Ok(Self {
            seq: row.int(0),
            status: status(row, 1)?,
            fetched: row.int(2) != 0,
            alert: row.time(3),
            original_sessions: sessions.map(|v| serde_json::from_str(&v)).transpose()?,
            message: serde_json::from_str(&row.text(5)?)?,
        })
    }

    pub fn answers(&self, question: &Message) -> bool {
        let m = &self.message;
        m.reply_to.as_ref() == Some(&question.id)
            && m.from == question.to
            && m.to == question.from
            && match &self.original_sessions {
                Some((src, dst)) => src == &question.src && dst == &question.dst,
                None => m.src == question.dst && m.dst == question.src,
            }
    }

    // Record a reported status. Only the first failure of a message that was still
    // on its way owes the sender a notice. A lost reply leaves its question open
    // instead. The delay lets a read receipt arrive first.
    pub fn settle(&mut self, host: &str, status: Status) {
        let active = self.status.waiting() || self.status == Status::Submitting;
        self.status = status;
        if status == Status::Submitted {
            self.alert = None;
        } else if active
            && !status.waiting()
            && self.message.sender() == host
            && self.message.reply_to.is_none()
        {
            let delay = if status == Status::Uncertain { 60 } else { 5 };
            self.alert = Some(now() + delay);
        }
    }

    // The recipient's host decides the outcome, so its final receipt also
    // replaces a local guess. Nothing undoes a submission.
    pub fn corrected_by(&self, receipt: Status) -> bool {
        self.status != receipt
            && match self.status {
                Status::Submitted => false,
                Status::Pending => true,
                _ => !receipt.waiting(),
            }
    }

    // An answer that an earlier session of its recipient can still read.
    pub fn unread_answer(&self, sent: bool) -> bool {
        !sent
            && self.message.reply_to.is_some()
            && !self.fetched
            && !matches!(self.status, Status::Expired | Status::Rejected)
    }

    pub fn recoverable(&self) -> bool {
        self.message.reply_to.is_none()
            && self.status == Status::Submitted
            && now().saturating_sub(self.message.created) < RETENTION
    }
}

fn status(row: &Row, column: i32) -> Result<Status> {
    Ok(serde_json::from_value(row.text(column)?.into())?)
}

/// The messages table. Within `Core::edit`, all changes belong to its transaction.
#[derive(Clone)]
pub struct Mailbox {
    pub store: Rc<Store>,
    #[cfg(test)]
    plans: Rc<std::cell::RefCell<BTreeSet<String>>>,
}

impl Mailbox {
    pub fn new(store: Store) -> Self {
        Self {
            store: Rc::new(store),
            #[cfg(test)]
            plans: Rc::default(),
        }
    }

    /// Messages that match a condition, oldest first. Values belong in `args`.
    pub fn select(&self, condition: &'static str, args: &[Arg]) -> Result<Vec<Mail>> {
        let sql = format!("SELECT {COLUMNS} FROM messages WHERE {condition} ORDER BY seq");
        #[cfg(test)]
        self.plans.borrow_mut().insert(sql.clone());
        self.store.query(&sql, args, Mail::read)
    }

    /// The queries so far that read every message.
    #[cfg(test)]
    pub fn scans(&self) -> Vec<String> {
        let mut scans = self.plans.take().into_iter().collect::<Vec<_>>();
        scans.retain(|sql| {
            let plan = format!("EXPLAIN QUERY PLAN {sql}");
            let steps = self.store.query(&plan, &[], |row| row.text(3)).unwrap();
            steps.iter().any(|step| step.starts_with("SCAN"))
        });
        scans
    }

    pub fn count(&self, condition: &'static str, args: &[Arg]) -> Result<usize> {
        let sql = format!("SELECT count(*) FROM messages WHERE {condition}");
        Ok(usize::try_from(self.store.count(&sql, args)?)?)
    }

    /// The stored row of exactly this message, if it still exists.
    pub fn find(&self, m: &Message) -> Result<Option<Mail>> {
        let rows = self.select("id=?1 AND sender=?2", &[(&m.id).into(), (&m.from).into()])?;
        Ok(rows.into_iter().find(|row| row.message == *m))
    }

    pub fn insert(&self, row: &Mail) -> Result<()> {
        let sessions = row.original_sessions.as_ref();
        let sessions = sessions.map(serde_json::to_string).transpose()?;
        self.store.run(
            "INSERT INTO messages (status, fetched, alert, original_sessions, message)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            &[
                row.status.name().into(),
                i64::from(row.fetched).into(),
                row.alert.into(),
                (&sessions).into(),
                (&serde_json::to_string(&row.message)?).into(),
            ],
        )?;
        Ok(())
    }

    /// Save what can change: the status, the read receipt and the alert.
    pub fn update(&self, row: &Mail) -> Result<()> {
        let changed = self.store.run(
            "UPDATE messages SET status=?2, fetched=?3, alert=?4 WHERE seq=?1",
            &[
                row.seq.into(),
                row.status.name().into(),
                i64::from(row.fetched).into(),
                row.alert.into(),
            ],
        )?;
        ensure!(changed == 1, "message no longer stored");
        Ok(())
    }

    pub fn drop_older_than(&self, oldest: u64) -> Result<()> {
        let sql = "DELETE FROM messages WHERE created<=?1";
        self.store.run(sql, &[oldest.into()])?;
        Ok(())
    }

    /// Drop the oldest messages, but never work still being delivered.
    pub fn drop_oldest(&self, count: usize) -> Result<()> {
        let count = i64::try_from(count)?;
        let dropped = self.store.run(
            "DELETE FROM messages WHERE seq IN (
               SELECT seq FROM messages WHERE status NOT IN ('pending', 'queued', 'submitting')
               ORDER BY seq LIMIT ?1)",
            &[count.into()],
        )?;
        ensure!(dropped == count, "history full of undelivered messages");
        Ok(())
    }

    /// Sessions on this host that a stored message still refers to.
    pub fn sessions(&self, host: &str) -> Result<BTreeSet<String>> {
        let rows = self.store.query(
            "SELECT sender_session FROM messages WHERE sender_host=?1
             UNION SELECT recipient_session FROM messages WHERE recipient_host=?1",
            &[host.into()],
            |row| row.text(0),
        )?;
        Ok(rows.into_iter().collect())
    }

    /// What a peer may know about the messages it sent here.
    pub fn receipts(&self, peer: &str) -> Result<Vec<(String, Status, bool)>> {
        self.store.query(
            "SELECT id, status, fetched FROM messages
             WHERE sender_host=?1 AND status<>'submitting' ORDER BY seq",
            &[peer.into()],
            |row| Ok((row.text(0)?, status(row, 1)?, row.int(2) != 0)),
        )
    }

    pub fn ids(&self) -> Result<BTreeSet<String>> {
        let rows = self
            .store
            .query("SELECT id FROM messages", &[], |row| row.text(0))?;
        Ok(rows.into_iter().collect())
    }

    /// Tests rewrite messages to simulate other hosts and the passing of time.
    #[cfg(test)]
    pub fn replace(&self, row: &Mail) -> Result<()> {
        self.update(row)?;
        let message = serde_json::to_string(&row.message)?;
        let args = [row.seq.into(), (&message).into()];
        self.store
            .run("UPDATE messages SET message=?2 WHERE seq=?1", &args)?;
        Ok(())
    }
}
