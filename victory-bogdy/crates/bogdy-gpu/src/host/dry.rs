//! Whether a host queue has run dry (`crate::submitearly`).

impl super::Host {
    /// Whether the card has run all that was sent to host queue `queue` as
    /// far as its fence says. A look: what another thread sends meanwhile is
    /// not seen, and what it decides is only whether to send sooner.
    pub(crate) fn dry(&self, queue: usize) -> bool {
        let sent = self.signalled[queue].load(std::sync::atomic::Ordering::Acquire);
        // SAFETY: a plain query of our fence.
        let run = unsafe { self.fences[queue].GetCompletedValue() };
        run >= sent
    }
}

impl super::HostList {
    /// Whether it holds commands besides barriers.
    pub(super) fn commands(&self) -> bool {
        self.gpu_work.load(std::sync::atomic::Ordering::Relaxed) >= super::GPU_COMMANDS
    }
}
