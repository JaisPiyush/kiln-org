//! `every` blocks (ADR 0017). SysTick counts milliseconds. The task's last act is a loop that
//! runs each block when its time is due and sleeps with `WFI` in between, so the blocks see the
//! task's variables and no two of them run at once.

use crate::{Dest, Gen};
use kiln_diag::Diagnostic;
use kiln_syntax::ast::*;

impl Gen<'_> {
    /// The interval of an `every`, in whole milliseconds.
    fn every_ms(&mut self, e: &EventBlock) -> Option<u32> {
        let EventHead::Every(x) = &e.head else {
            return None;
        };
        let us = match &self.ast.expr(*x).kind {
            ExprKind::Field { name, .. } => self.ck.units.get(&name.span.start).copied(),
            _ => None,
        };
        match us {
            Some(us) if us >= 1000 && us % 1000 == 0 => Some(us / 1000),
            _ => {
                self.diags.push(
                    Diagnostic::error(
                        "E0391",
                        self.ast.expr(*x).span,
                        "an `every` interval must be a whole number of milliseconds, written out",
                    )
                    .with_help("write it as a quantity such as `500.ms` or `2.s`"),
                );
                None
            }
        }
    }

    /// Emits the scheduler for the `every` statements in `rest` plus the app's own, and ends the
    /// function: the loop never exits.
    pub(crate) fn scheduler(&mut self, rest: &[Stmt]) {
        let mut events: Vec<&EventBlock> = Vec::new();
        for s in rest {
            match &s.kind {
                StmtKind::Event(e) => events.push(e),
                _ => {
                    self.diags.push(
                        Diagnostic::error(
                            "E0391",
                            s.span,
                            "nothing can follow an `every` block: the blocks run forever",
                        )
                        .with_help("move this statement above the first `every`"),
                    );
                    return;
                }
            }
        }
        if self.in_main_task {
            let app: Vec<&EventBlock> = self.app_events.clone();
            events.extend(app);
        }
        let mut periods = Vec::new();
        for e in &events {
            if !matches!(e.head, EventHead::Every(_)) {
                self.span = e.span;
                self.unsupported("`on` and `after` event blocks");
                return;
            }
            let Some(p) = self.every_ms(e) else { return };
            periods.push(p);
        }
        self.line("kn_rt_timer_start();");
        for (i, p) in periods.iter().enumerate() {
            self.line(&format!("uint32_t kn_due{i} = kn_rt_millis() + {p}u;"));
        }
        self.line("for (;;) {");
        self.indent += 1;
        self.line("uint32_t kn_now = kn_rt_millis();");
        for (i, e) in events.iter().enumerate() {
            self.line(&format!("if ((int32_t)(kn_now - kn_due{i}) >= 0) {{"));
            self.indent += 1;
            self.line(&format!("kn_due{i} += {}u;", periods[i]));
            self.block_into(&e.body, &Dest::Discard);
            self.indent -= 1;
            self.line("}");
        }
        self.line("kn_rt_wfi();");
        self.indent -= 1;
        self.line("}");
        self.f.dead = true;
    }
}
