module
prelude
public import Expected
import Captured
import Spec
import Anneal.MirWp
import Anneal.MirWp.Reflection

namespace Proof

open Trusted.MirAst Trusted.MirSemantics Anneal.MirWp Spec

def nextL : Phase → Seen → Phase
  | _, .sent => .sent
  | _, .sentWhileBusy => .open
  | .sent, .started | .sent, .snapshotBusy | .sent, .rosterRunning => .sent
  | _, .started | _, .snapshotBusy | _, .rosterRunning => .open
  | .sent, .snapshotWaiting => .sent
  | _, .snapshotWaiting => .idle
  | .idle, .handedOverRunning => .idle
  | _, .handedOverRunning => .open
  | _, _ => .idle

def reportL : Phase → Seen → Report
  | .idle, .ended | .idle, .snapshotDelivered | .idle, .rosterIdle => .nothing
  | _, .ended | _, .snapshotDelivered | _, .rosterIdle => .finished
  | .open, .snapshotWaiting => .finished
  | .idle, .snapshotNeverStarted => .nothing
  | .sent, .snapshotNeverStarted => .neverStarted
  | .open, .snapshotNeverStarted => .finished
  | _, _ => .nothing

def owedL : Phase → Bool
  | .idle => false
  | _ => true

def becomesL (phase : Phase) (seen : Seen) (to : Phase) : Bool := Nat.beq to.variant (nextL phase seen).variant
def reportsL (phase : Phase) (seen : Seen) (r : Report) : Bool := Nat.beq r.variant (reportL phase seen).variant


def ret (answer : Bool) : TerminalOut := .returned ⟨.bool answer, ⟨[]⟩⟩

theorem owedExec (phase : Phase) :
    execProg (entryProgForBody Captured.program 0) 200
      { args := enumArgs Captured.body_0 0 [phase.variant] } (fun o => o = ret (owedL phase)) := by
  cases phase <;> exact rfl

theorem becomesExec (phase : Phase) (seen : Seen) (to : Phase) :
    execProg (entryProgForBody Captured.program 1) 200
      { args := enumArgs Captured.body_1 0 [phase.variant, seen.variant, to.variant] }
      (fun o => o = ret (becomesL phase seen to)) := by
  cases phase <;> cases seen <;> cases to <;> exact rfl

theorem reportsExec (phase : Phase) (seen : Seen) (report : Report) :
    execProg (entryProgForBody Captured.program 2) 200
      { args := enumArgs Captured.body_2 0 [phase.variant, seen.variant, report.variant] }
      (fun o => o = ret (reportsL phase seen report)) := by
  cases phase <;> cases seen <;> cases report <;> exact rfl

theorem owedNamed : bodyNamed Captured.program.bodies 0 "rust-path-v1::owed" = some (0, Captured.body_0) := rfl
theorem becomesNamed : bodyNamed Captured.program.bodies 0 "rust-path-v1::becomes" = some (1, Captured.body_1) := rfl
theorem reportsNamed : bodyNamed Captured.program.bodies 0 "rust-path-v1::reports" = some (2, Captured.body_2) := rfl

theorem answersOfExec {name : String} {index : Nat} {body : Body} {variants : List Nat} {answer : Bool}
    (named : bodyNamed Captured.program.bodies 0 name = some (index, body))
    (run : execProg (entryProgForBody Captured.program index) 200 { args := enumArgs body 0 variants }
      (fun o => o = ret answer)) :
    Answers Captured.program name variants answer :=
  let r := spec_and_behavior_of_wp_eq (wpProg_of_execProg run)
  ⟨index, body, named, r.2.2.2 _ rfl, r.2.1⟩

theorem answersUnique {name : String} {variants : List Nat} {a b : Bool}
    (ha : Answers Captured.program name variants a) (hb : Answers Captured.program name variants b) : a = b := by
  match ha, hb with
  | ⟨_, _, na, sat, _⟩, ⟨_, _, nb, _, beh⟩ =>
    rw [na] at nb
    cases nb
    have same := sat.2 _ beh
    cases same
    rfl

theorem owedAnswer (phase : Phase) : Owed Captured.program phase (owedL phase) :=
  answersOfExec owedNamed (owedExec phase)

theorem becomesAnswer (phase : Phase) (seen : Seen) (to : Phase) :
    Becomes Captured.program phase seen to (becomesL phase seen to) :=
  answersOfExec becomesNamed (becomesExec phase seen to)

theorem reportsAnswer (phase : Phase) (seen : Seen) (report : Report) :
    Reports Captured.program phase seen report (reportsL phase seen report) :=
  answersOfExec reportsNamed (reportsExec phase seen report)

theorem decided : Decided Captured.program :=
  ⟨fun phase => ⟨owedL phase, owedAnswer phase⟩,
   fun phase seen => ⟨nextL phase seen, fun other => becomesAnswer phase seen other⟩,
   fun phase seen => ⟨reportL phase seen, fun other => reportsAnswer phase seen other⟩⟩

theorem phaseOfBeq : ∀ {a b : Phase}, Nat.beq a.variant b.variant = true → a = b := by
  intro a b h
  cases a <;> cases b <;> first | rfl | cases h

theorem reportOfBeq : ∀ {a b : Report}, Nat.beq a.variant b.variant = true → a = b := by
  intro a b h
  cases a <;> cases b <;> first | rfl | cases h

theorem stepsEq {phase : Phase} {seen : Seen} {next : Phase} {report : Report}
    (h : Steps Captured.program phase seen next report) :
    next = nextL phase seen ∧ report = reportL phase seen :=
  ⟨phaseOfBeq (answersUnique h.1 (becomesAnswer phase seen next)).symm,
   reportOfBeq (answersUnique h.2 (reportsAnswer phase seen report)).symm⟩

theorem owedEq {phase : Phase} {answer : Bool} (h : Owed Captured.program phase answer) :
    owedL phase = answer :=
  answersUnique (owedAnswer phase) h


def World.beqB (a b : Bool) : Bool := match a, b with | true, true => true | false, false => true | _, _ => false

def World.same (a b : World) : Bool :=
  Nat.beq a.finished b.finished && Nat.beq a.neverStarted b.neverStarted && Nat.beq a.level b.level &&
  Nat.beq a.pushLevel b.pushLevel && Nat.beq a.cursor b.cursor && Nat.beq a.seenLevel b.seenLevel &&
  Nat.beq a.phase.variant b.phase.variant && World.beqB a.runs b.runs && World.beqB a.graceOver b.graceOver &&
  World.beqB a.snapshotAfterGrace b.snapshotAfterGrace && World.beqB a.sent b.sent &&
  World.beqB a.steered b.steered && World.beqB a.attached b.attached && World.beqB a.roster b.roster &&
  World.beqB a.eventPushed b.eventPushed && World.beqB a.rosterPushed b.rosterPushed &&
  World.beqB a.external b.external && World.beqB a.noticed b.noticed

def memW (x : World) : List World → Bool
  | [] => false
  | y :: ys => World.same x y || memW x ys

def allW (f : World → Bool) : List World → Bool
  | [] => true
  | y :: ys => f y && allW f ys

def gSend (w : World) : Bool := decide (w.external = false ∧ w.sent = false ∧ w.attached = true)
def fSend (w : World) : World := ({ w with sent := true, noticed := true, phase := nextL w.phase .sent }).tally (reportL w.phase .sent)
def gSteer (w : World) : Bool := decide ((w.sent = true ∨ w.external = true) ∧ w.steered = false ∧ w.attached = true ∧ w.cursor = 1 ∧ w.level = 1)
def fSteer (w : World) : World := ({ w with steered := true, phase := nextL w.phase .sentWhileBusy }).tally (reportL w.phase .sentWhileBusy)
def gStarts (w : World) : Bool := decide (w.runs = true ∧ (w.sent = true ∨ w.external = true) ∧ w.level = 0)
def fStarts (w : World) : World := { w with level := 1 }
def gEnds (w : World) : Bool := decide (w.level = 1)
def fEnds (w : World) : World := { w with level := 2 }
def gGrace (w : World) : Bool := decide (w.sent = true ∧ w.graceOver = false ∧ (w.runs = false ∨ 1 ≤ w.level))
def fGrace (w : World) : World := { w with graceOver := true }
def gEvent (w : World) : Bool := decide (w.pushLevel ≤ w.level ∧ w.eventPushed = false ∧ w.attached = true ∧ w.cursor < w.pushLevel)
def fEvent (w : World) : World := ({ w with eventPushed := true, cursor := w.pushLevel, seenLevel := higher w.seenLevel w.pushLevel, noticed := w.noticed || Nat.beq w.pushLevel 1, phase := nextL w.phase (eventAt w.pushLevel) }.tally (reportL w.phase (eventAt w.pushLevel))).advance
def gDropped (w : World) : Bool := decide (w.pushLevel ≤ w.level ∧ w.eventPushed = false ∧ (w.attached = false ∨ w.pushLevel ≤ w.cursor))
def fDropped (w : World) : World := { w with eventPushed := true }.advance
def gRoster (w : World) : Bool := decide (w.pushLevel ≤ w.level ∧ w.rosterPushed = false ∧ w.seenLevel ≤ w.pushLevel ∧ w.attached = false ∧ w.roster = !(Nat.beq w.pushLevel 1))
def fRoster (w : World) : World := ({ w with rosterPushed := true, roster := Nat.beq w.pushLevel 1, noticed := w.noticed || Nat.beq w.pushLevel 1, phase := nextL w.phase (rosterAt w.pushLevel) }.tally (reportL w.phase (rosterAt w.pushLevel))).advance
def gNoted (w : World) : Bool := decide (w.pushLevel ≤ w.level ∧ w.rosterPushed = false ∧ w.seenLevel ≤ w.pushLevel ∧ (w.attached = true ∨ w.roster = Nat.beq w.pushLevel 1))
def fNoted (w : World) : World := { w with rosterPushed := true, roster := Nat.beq w.pushLevel 1 }.advance
def gCoalesced (w : World) : Bool := decide (w.pushLevel < w.level ∧ w.rosterPushed = false)
def fCoalesced (w : World) : World := { w with rosterPushed := true }.advance
def isSentB : Phase → Bool
  | .sent => true
  | _ => false
def gSnapBusy (w : World) : Bool := decide (w.level = 1)
def fSnapBusy (w : World) : World := ({ w.attach with noticed := true, phase := nextL w.phase .snapshotBusy }.tally (reportL w.phase .snapshotBusy))
def gSnapSent (w : World) : Bool := decide (w.level ≠ 1 ∧ isSentB w.phase = true)
def fSnapSent (w : World) : World := ({ w.attach with phase := nextL w.phase (snapshotOfSent w) }.tally (reportL w.phase (snapshotOfSent w)))
def gSnapIdle (w : World) : Bool := decide (w.level ≠ 1 ∧ isSentB w.phase = false)
def fSnapIdle (seen : Seen) (w : World) : World := ({ w.attach with phase := nextL w.phase seen }.tally (reportL w.phase seen))
def gDetach (w : World) : Bool := decide (w.attached = true ∧ owedL w.phase = false ∧ w.cursor ≠ 1)
def fDetach (w : World) : World := { w with attached := false }

def moves : List ((World → Bool) × (World → World)) :=
  [(gSend, fSend), (gSteer, fSteer), (gStarts, fStarts), (gEnds, fEnds), (gGrace, fGrace),
   (gEvent, fEvent), (gDropped, fDropped), (gRoster, fRoster), (gNoted, fNoted),
   (gCoalesced, fCoalesced), (gSnapBusy, fSnapBusy), (gSnapSent, fSnapSent),
   (gSnapIdle, fSnapIdle .snapshotDelivered), (gSnapIdle, fSnapIdle .snapshotWaiting),
   (gSnapIdle, fSnapIdle .snapshotNeverStarted), (gDetach, fDetach)]

def holdsB (w : World) : Bool :=
  decide (w.finished + w.neverStarted ≤ 1) &&
  decide (w.finished = 1 → w.level = 2) &&
  decide (w.neverStarted = 1 → w.runs = false) &&
  decide (w.runs = true → w.seenLevel = 2 → w.noticed = true → w.finished = 1 ∧ owedL w.phase = false) &&
  decide (w.runs = true → w.level = 2 → w.pushLevel = 3 →
    (w.finished = 1 ∧ owedL w.phase = false) ∨ (w.finished = 0 ∧ owedL w.phase = true) ∨
    (w.finished = 0 ∧ w.noticed = false ∧ owedL w.phase = false)) &&
  decide (w.runs = false → w.snapshotAfterGrace = true → w.neverStarted = 1 ∧ owedL w.phase = false)

def reach : List World := [
  ⟨true, false, false, 0, false, false, false, false, .idle, true, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨false, false, false, 0, false, false, false, false, .idle, true, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, true, false, 0, false, false, false, false, .idle, true, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, true, false, 0, false, false, false, false, .idle, false, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, false, true, 0, false, false, true, false, .sent, true, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, false, false, 0, false, false, false, false, .idle, false, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨false, false, true, 0, false, false, true, false, .sent, true, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨false, false, false, 0, false, false, false, false, .idle, false, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, true, false, 1, false, false, false, false, .idle, true, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, true, false, 1, false, false, false, false, .idle, false, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, false, true, 1, false, false, true, false, .sent, true, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨false, false, true, 0, true, false, true, false, .sent, true, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, true, true, 1, false, false, false, false, .open, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, true, false, 1, false, false, false, false, .idle, true, 0, true, 1, false, true, 0, 0, 0⟩,
  ⟨true, true, true, 1, false, false, false, false, .open, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, true, false, 1, false, false, false, false, .idle, false, 0, false, 1, true, false, 0, 0, 0⟩,
  ⟨true, true, true, 1, false, false, false, false, .open, false, 0, true, 1, false, true, 0, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .sent, true, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, false, true, 1, true, false, true, false, .sent, true, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, false, true, 1, false, false, true, false, .sent, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, false, false, true, false, .sent, true, 0, true, 1, false, true, 0, 0, 0⟩,
  ⟨true, false, true, 1, false, false, true, false, .sent, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨false, false, true, 0, true, true, true, false, .idle, true, 0, false, 1, false, false, 0, 0, 1⟩,
  ⟨true, true, true, 2, false, false, false, false, .open, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 0, true, 1, false, true, 0, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 0, false, 1, false, true, 0, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 2, false, 1, false, false, 2, 0, 0⟩,
  ⟨true, true, true, 1, false, false, false, true, .open, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, true, true, 1, false, false, false, false, .open, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, true, true, 1, false, false, false, false, .open, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, true, false, 1, false, false, false, false, .idle, false, 0, true, 1, false, true, 0, 0, 0⟩,
  ⟨true, true, true, 1, false, false, false, true, .open, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .open, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 0, false, 1, true, false, 0, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .open, false, 0, true, 1, false, true, 0, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 0, false, 1, false, true, 0, 0, 0⟩,
  ⟨true, true, true, 1, false, false, false, false, .open, false, 0, true, 2, false, false, 0, 0, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .sent, true, 0, false, 1, false, false, 0, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .sent, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .sent, true, 0, true, 1, false, true, 0, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .sent, true, 0, false, 1, false, true, 0, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, true, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 1, true, false, true, false, .sent, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, false, true, false, .sent, true, 0, true, 1, false, true, 0, 0, 0⟩,
  ⟨true, false, true, 1, true, true, true, false, .sent, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, false, false, true, true, .open, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, false, false, true, false, .sent, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, false, false, true, false, .sent, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 1, false, false, true, true, .open, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .sent, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, false, true, false, .sent, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨false, false, true, 0, true, true, true, false, .idle, false, 0, false, 1, false, false, 0, 0, 1⟩,
  ⟨true, true, true, 2, false, false, false, false, .open, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .open, true, 1, false, 2, false, false, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, true, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 2, true, 1, false, true, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 0, true, 1, false, true, 0, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 2, false, 1, false, true, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 2, false, 1, true, false, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 2, false, 1, false, false, 2, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .open, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, true, true, 1, false, false, false, true, .open, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, true, true, 1, false, false, false, true, .open, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .open, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, true, false, 1, false, false, false, false, .idle, false, 0, true, 2, false, false, 0, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .open, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .open, true, 1, false, 1, false, true, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, true, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .open, false, 0, true, 2, false, false, 0, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 0, false, 2, false, false, 0, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, true, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .sent, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .sent, true, 0, true, 1, false, true, 0, 0, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .sent, true, 0, false, 1, false, true, 0, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, true, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .sent, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .sent, true, 1, false, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, true, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, true, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, true, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, true, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, false, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 1, true, false, true, true, .open, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, false, true, false, .sent, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, true, true, false, .sent, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, true, true, false, .sent, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, true, true, true, .open, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .sent, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .open, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, false, false, true, true, .open, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, false, false, true, true, .open, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .sent, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, false, true, false, .sent, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .open, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, false, true, true, .open, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .sent, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .sent, true, 1, false, 1, false, true, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, true, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .open, true, 1, false, 2, false, true, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, true, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, true, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, true, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, false, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 2, true, 2, false, false, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 2, true, 1, false, true, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 0, true, 2, false, false, 0, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 2, false, 2, false, false, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 2, false, 1, false, true, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 2, false, 1, true, false, 2, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .open, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .open, true, 1, false, 2, false, false, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, true, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .open, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .open, true, 1, false, 1, false, true, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, true, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, true, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, false, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .open, false, 0, true, 2, true, false, 0, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, false, 0, false, 2, false, true, 0, 1, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 0, false, 2, true, false, 0, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 0, false, 2, false, true, 0, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, false, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .sent, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .sent, true, 1, false, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, true, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, true, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, true, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, false, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, true, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .sent, true, 1, false, 2, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, true, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, true, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, true, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, true, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, false, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, true, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, false, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, true, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, false, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, false, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .open, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, false, true, true, .open, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, true, true, true, .open, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, true, true, false, .sent, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .sent, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, true, true, true, .open, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .sent, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .open, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .sent, true, 1, false, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .open, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .open, true, 1, false, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, true, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .open, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 1, true, false, true, true, .open, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .sent, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .open, true, 1, false, 1, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .open, true, 1, false, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, true, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .sent, true, 1, false, 1, false, true, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, true, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, false, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, true, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, false, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, false, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, false, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 2, true, 2, true, false, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 2, false, 2, false, true, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 2, true, 2, false, false, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 0, true, 2, true, false, 0, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 2, false, 2, true, false, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 2, false, 2, false, false, 2, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, true, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .open, true, 1, false, 2, false, true, 1, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, true, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, true, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, true, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, false, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, true, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, true, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, false, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, false, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, false, 0, false, 3, false, false, 0, 1, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 0, false, 3, false, false, 0, 0, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, true, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .sent, true, 1, false, 2, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, true, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, true, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, true, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, false, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, false, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, false, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, true, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, false, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, true, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, true, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, false, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, false, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, true, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, false, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, false, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, false, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, false, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .open, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .open, true, 1, false, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, true, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 1, true, true, true, true, .open, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .open, true, 1, false, 1, true, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .sent, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .sent, true, 1, false, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .open, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .open, true, 1, false, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, true, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, true, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .open, true, 1, false, 2, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, true, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, true, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, true, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, true, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, false, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .open, true, 1, true, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, true, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .open, true, 1, false, 1, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, true, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, true, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, false, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, false, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, false, .idle, false, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, true, 2, false, 3, false, false, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 2, true, 2, true, false, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 2, false, 2, false, true, 2, 0, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 2, false, 2, true, false, 2, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, true, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, false, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, true, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, false, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, false, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, false, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, false, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, false, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, true, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, true, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, false, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, true, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, false, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, true, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, false, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, false, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, false, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, true, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, false, .idle, false, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, false, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, false, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, true, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .open, true, 1, false, 2, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, true, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, true, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, true, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, false, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .open, true, 1, true, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .open, true, 1, false, 2, false, false, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .sent, true, 1, false, 2, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, true, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, true, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, false, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, true, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, false, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, true, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, true, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, false, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, false, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, true, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, false, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, false, 2, false, 1, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, true, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, false, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, true, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, false, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, false, 2, false, 1, false, false, 2, 1, 0⟩,
  ⟨true, true, false, 2, false, false, false, false, .idle, false, 2, false, 3, false, false, 2, 0, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, false, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, true, true, 2, false, false, false, true, .idle, false, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, true, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, false, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, false, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, false, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, false, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, false, .idle, false, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, true, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, true, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, false, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, true, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, false, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, true, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, false, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, false, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .open, true, 1, false, 2, false, true, 1, 0, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, false, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, false, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, false, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, true, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, false, false, true, true, .idle, false, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, false, 2, true, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, false, 2, false, 2, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, false, 2, true, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, false, 2, false, 1, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, false, .idle, false, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, true, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, false, 2, false, 3, false, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, false, 2, true, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, false, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, false, 2, false, 2, true, false, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, false, true, true, .idle, false, 2, false, 2, false, true, 2, 1, 0⟩,
  ⟨true, false, true, 2, true, true, true, true, .idle, false, 2, false, 3, false, false, 2, 1, 0⟩
]

theorem splitAnd {a b : Bool} (h : (a && b) = true) : a = true ∧ b = true := by
  cases a <;> cases b <;> first | exact ⟨rfl, rfl⟩ | cases h

theorem boolOfBeq {a b : Bool} (h : World.beqB a b = true) : a = b := by
  cases a <;> cases b <;> first | rfl | cases h

theorem sameEq {a b : World} (h : World.same a b = true) : a = b := by
  cases a
  cases b
  have ⟨h, e18⟩ := splitAnd h
  have ⟨h, e17⟩ := splitAnd h
  have ⟨h, e16⟩ := splitAnd h
  have ⟨h, e15⟩ := splitAnd h
  have ⟨h, e14⟩ := splitAnd h
  have ⟨h, e13⟩ := splitAnd h
  have ⟨h, e12⟩ := splitAnd h
  have ⟨h, e11⟩ := splitAnd h
  have ⟨h, e10⟩ := splitAnd h
  have ⟨h, e9⟩ := splitAnd h
  have ⟨h, e8⟩ := splitAnd h
  have ⟨h, e7⟩ := splitAnd h
  have ⟨h, e6⟩ := splitAnd h
  have ⟨h, e5⟩ := splitAnd h
  have ⟨h, e4⟩ := splitAnd h
  have ⟨h, e3⟩ := splitAnd h
  have ⟨e1, e2⟩ := splitAnd h
  cases Nat.eq_of_beq_eq_true e1
  cases Nat.eq_of_beq_eq_true e2
  cases Nat.eq_of_beq_eq_true e3
  cases Nat.eq_of_beq_eq_true e4
  cases Nat.eq_of_beq_eq_true e5
  cases Nat.eq_of_beq_eq_true e6
  cases phaseOfBeq e7
  cases boolOfBeq e8
  cases boolOfBeq e9
  cases boolOfBeq e10
  cases boolOfBeq e11
  cases boolOfBeq e12
  cases boolOfBeq e13
  cases boolOfBeq e14
  cases boolOfBeq e15
  cases boolOfBeq e16
  cases boolOfBeq e17
  cases boolOfBeq e18
  rfl

theorem allMem {f : World → Bool} : ∀ {l : List World} {x : World},
    allW f l = true → memW x l = true → f x = true
  | [], _, _, hm => by cases hm
  | y :: ys, x, ha, hm => by
    have ⟨hy, hys⟩ := splitAnd ha
    change (World.same x y || memW x ys) = true at hm
    cases hs : World.same x y with
    | true =>
      cases sameEq hs
      exact hy
    | false =>
      rw [hs] at hm
      exact allMem hys hm

theorem closed {g : World → Bool} {f : World → World}
    (check : allW (fun y => !g y || memW (f y) reach) reach = true)
    {x : World} (hx : memW x reach = true) (hg : g x = true) : memW (f x) reach = true := by
  have h := allMem check hx
  rw [hg] at h
  exact h

theorem closedSend : allW (fun y => !gSend y || memW (fSend y) reach) reach = true := by decide +kernel
theorem closedSteer : allW (fun y => !gSteer y || memW (fSteer y) reach) reach = true := by decide +kernel
theorem closedStarts : allW (fun y => !gStarts y || memW (fStarts y) reach) reach = true := by decide +kernel
theorem closedEnds : allW (fun y => !gEnds y || memW (fEnds y) reach) reach = true := by decide +kernel
theorem closedGrace : allW (fun y => !gGrace y || memW (fGrace y) reach) reach = true := by decide +kernel
theorem closedEvent : allW (fun y => !gEvent y || memW (fEvent y) reach) reach = true := by decide +kernel
theorem closedDropped : allW (fun y => !gDropped y || memW (fDropped y) reach) reach = true := by decide +kernel
theorem closedRoster : allW (fun y => !gRoster y || memW (fRoster y) reach) reach = true := by decide +kernel
theorem closedNoted : allW (fun y => !gNoted y || memW (fNoted y) reach) reach = true := by decide +kernel
theorem closedCoalesced : allW (fun y => !gCoalesced y || memW (fCoalesced y) reach) reach = true := by decide +kernel
theorem closedSnapBusy : allW (fun y => !gSnapBusy y || memW (fSnapBusy y) reach) reach = true := by decide +kernel
theorem closedSnapSent : allW (fun y => !gSnapSent y || memW (fSnapSent y) reach) reach = true := by decide +kernel
theorem closedSnapDelivered : allW (fun y => !gSnapIdle y || memW ((fSnapIdle .snapshotDelivered) y) reach) reach = true := by decide +kernel
theorem closedSnapWaiting : allW (fun y => !gSnapIdle y || memW ((fSnapIdle .snapshotWaiting) y) reach) reach = true := by decide +kernel
theorem closedSnapNeverStarted : allW (fun y => !gSnapIdle y || memW ((fSnapIdle .snapshotNeverStarted) y) reach) reach = true := by decide +kernel
theorem closedDetach : allW (fun y => !gDetach y || memW (fDetach y) reach) reach = true := by decide +kernel
theorem allHold : allW holdsB reach = true := by decide +kernel

theorem sentB {phase : Phase} (h : phase = .sent) : isSentB phase = true := by
  subst h
  rfl

theorem notSentB {phase : Phase} (h : phase ≠ .sent) : isSentB phase = false := by
  cases phase
  · rfl
  · exact (h rfl).elim
  · rfl

theorem reachMem {w : World} (h : Reach Captured.program w) : memW w reach = true := by
  induction h with
  | begin runs => cases runs <;> decide +kernel
  | beginElsewhere attached => cases attached <;> decide +kernel
  | send _ hx hs ha st ih =>
    have ⟨hn, hr⟩ := stepsEq st
    subst hn; subst hr
    exact closed closedSend ih (decide_eq_true ⟨hx, hs, ha⟩)
  | steer _ hs hst ha hc hl st ih =>
    have ⟨hn, hr⟩ := stepsEq st
    subst hn; subst hr
    exact closed closedSteer ih (decide_eq_true ⟨hs, hst, ha, hc, hl⟩)
  | daemonStarts _ hr hs hl ih => exact closed closedStarts ih (decide_eq_true ⟨hr, hs, hl⟩)
  | daemonEnds _ hl ih => exact closed closedEnds ih (decide_eq_true hl)
  | graceEnds _ hs hg ho ih => exact closed closedGrace ih (decide_eq_true ⟨hs, hg, ho⟩)
  | eventArrives _ hl he ha hc st ih =>
    have ⟨hn, hr⟩ := stepsEq st
    subst hn; subst hr
    exact closed closedEvent ih (decide_eq_true ⟨hl, he, ha, hc⟩)
  | eventDropped _ hl he ho ih => exact closed closedDropped ih (decide_eq_true ⟨hl, he, ho⟩)
  | rosterArrives _ hl hp hs ha hr0 st ih =>
    have ⟨hn, hr⟩ := stepsEq st
    subst hn; subst hr
    exact closed closedRoster ih (decide_eq_true ⟨hl, hp, hs, ha, hr0⟩)
  | rosterNoted _ hl hp hs ho ih => exact closed closedNoted ih (decide_eq_true ⟨hl, hp, hs, ho⟩)
  | rosterCoalesced _ hl hp ih => exact closed closedCoalesced ih (decide_eq_true ⟨hl, hp⟩)
  | snapshotBusy _ hl st ih =>
    have ⟨hn, hr⟩ := stepsEq st
    subst hn; subst hr
    exact closed closedSnapBusy ih (decide_eq_true hl)
  | snapshotOfSent _ hl hp st ih =>
    have ⟨hn, hr⟩ := stepsEq st
    subst hn; subst hr
    exact closed closedSnapSent ih (decide_eq_true ⟨hl, sentB hp⟩)
  | snapshotIdle _ hl hp hseen st ih =>
    have ⟨hn, hr⟩ := stepsEq st
    subst hn; subst hr
    have g : gSnapIdle _ = true := decide_eq_true ⟨hl, notSentB hp⟩
    cases hseen with
    | inl e =>
      subst e
      exact closed closedSnapDelivered ih g
    | inr e =>
      cases e with
      | inl e =>
        subst e
        exact closed closedSnapWaiting ih g
      | inr e =>
        subst e
        exact closed closedSnapNeverStarted ih g
  | detach _ ha ho hc ih => exact closed closedDetach ih (decide_eq_true ⟨ha, owedEq ho, hc⟩)

theorem owedOf {phase : Phase} {answer : Bool} (h : owedL phase = answer) : Owed Captured.program phase answer :=
  h ▸ owedAnswer phase

theorem holds {w : World} (h : Reach Captured.program w) : Holds Captured.program w := by
  have all := allMem allHold (reachMem h)
  have ⟨all, c6⟩ := splitAnd all
  have ⟨all, c5⟩ := splitAnd all
  have ⟨all, c4⟩ := splitAnd all
  have ⟨all, c3⟩ := splitAnd all
  have ⟨c1, c2⟩ := splitAnd all
  refine ⟨of_decide_eq_true c1, of_decide_eq_true c2, of_decide_eq_true c3, fun r s n => ?_,
    fun r l p => ?_, fun r g => ?_⟩
  · have ⟨f, o⟩ := of_decide_eq_true c4 r s n
    exact ⟨f, owedOf o⟩
  · cases of_decide_eq_true c5 r l p with
    | inl x => exact Or.inl ⟨x.1, owedOf x.2⟩
    | inr x =>
      cases x with
      | inl y => exact Or.inr (Or.inl ⟨y.1, owedOf y.2⟩)
      | inr y => exact Or.inr (Or.inr ⟨y.1, y.2.1, owedOf y.2.2⟩)
  · have ⟨n, o⟩ := of_decide_eq_true c6 r g
    exact ⟨n, owedOf o⟩

theorem law : runEndsOnce Captured.program := ⟨decided, fun _ h => holds h⟩


theorem notAddLt : ∀ (n k : Nat), k + n < n → False
  | 0, k, h => Nat.not_succ_le_zero k h
  | n + 1, k, h => notAddLt n k (Nat.le_of_succ_le_succ h)

theorem phaseOfLt : ∀ (i : Nat), i < 3 → ∃ phase : Phase, phase.variant = i
  | 0, _ => ⟨.idle, rfl⟩
  | 1, _ => ⟨.sent, rfl⟩
  | 2, _ => ⟨.open, rfl⟩
  | _ + 3, h => (notAddLt 3 _ h).elim

theorem reportOfLt : ∀ (i : Nat), i < 3 → ∃ report : Report, report.variant = i
  | 0, _ => ⟨.nothing, rfl⟩
  | 1, _ => ⟨.finished, rfl⟩
  | 2, _ => ⟨.neverStarted, rfl⟩
  | _ + 3, h => (notAddLt 3 _ h).elim

theorem seenOfLt : ∀ (i : Nat), i < 14 → ∃ seen : Seen, seen.variant = i
  | 0, _ => ⟨.sent, rfl⟩
  | 1, _ => ⟨.sentWhileBusy, rfl⟩
  | 2, _ => ⟨.started, rfl⟩
  | 3, _ => ⟨.ended, rfl⟩
  | 4, _ => ⟨.snapshotBusy, rfl⟩
  | 5, _ => ⟨.snapshotDelivered, rfl⟩
  | 6, _ => ⟨.snapshotWaiting, rfl⟩
  | 7, _ => ⟨.snapshotNeverStarted, rfl⟩
  | 8, _ => ⟨.rosterRunning, rfl⟩
  | 9, _ => ⟨.rosterIdle, rfl⟩
  | 10, _ => ⟨.rowGone, rfl⟩
  | 11, _ => ⟨.handedOverRunning, rfl⟩
  | 12, _ => ⟨.handedOverIdle, rfl⟩
  | 13, _ => ⟨.dropped, rfl⟩
  | _ + 14, h => (notAddLt 14 _ h).elim

theorem wfOf {index : Nat} {args : List Val} {post : TerminalOut → Prop}
    (run : execProg (entryProgForBody Captured.program index) 200 { args := args } post) :
    WellFormed (entryProgForBody Captured.program index) { args := args } :=
  (wellFormed_and_spec_of_wp_base _ _ _ _ (wpProg_of_execProg run)).1.1

theorem enumArg {v : Val} {ty : MirTy} {E : EnumTy} (hty : ty = .enum E) (h : checkVal v ty = true) :
    ∃ i : Fin E.discriminants.length, v = .enumVal E i.val := by
  subst hty
  exact (checkVal_enum_iff.mp h).2

theorem oneArg {body : Body} {args : List Val} {ty : MirTy}
    (params : (body.locals.drop 1).take body.argumentCount = [ty]) (valid : ValidEntryArgs body args) :
    ∃ v, args = [v] ∧ checkVal v ty = true := by
  unfold ValidEntryArgs at valid
  rw [params] at valid
  have ⟨v, rest, e, hv, hr⟩ := checkArgsMatch_cons_iff.mp valid
  cases checkArgsMatch_nil_iff.mp hr
  exact ⟨v, e, hv⟩

theorem threeArgs {body : Body} {args : List Val} {t1 t2 t3 : MirTy}
    (params : (body.locals.drop 1).take body.argumentCount = [t1, t2, t3]) (valid : ValidEntryArgs body args) :
    ∃ a b c, args = [a, b, c] ∧ checkVal a t1 = true ∧ checkVal b t2 = true ∧ checkVal c t3 = true := by
  unfold ValidEntryArgs at valid
  rw [params] at valid
  have ⟨a, r1, e1, ha, h1⟩ := checkArgsMatch_cons_iff.mp valid
  have ⟨b, r2, e2, hb, h2⟩ := checkArgsMatch_cons_iff.mp h1
  have ⟨c, r3, e3, hc, h3⟩ := checkArgsMatch_cons_iff.mp h2
  cases checkArgsMatch_nil_iff.mp h3
  subst e3
  subst e2
  exact ⟨a, b, c, e1, ha, hb, hc⟩

theorem wfOwed (args : List Val) (valid : ValidEntryArgs Captured.body_0 args) :
    WellFormed (entryProgForBody Captured.program 0) { args := args } := by
  have ⟨v, e, hv⟩ := oneArg rfl valid
  subst e
  have ⟨i, ei⟩ := enumArg rfl hv
  subst ei
  have ⟨phase, hp⟩ := phaseOfLt i.val i.isLt
  have run := owedExec phase
  rw [hp] at run
  exact wfOf run

theorem wfBecomes (args : List Val) (valid : ValidEntryArgs Captured.body_1 args) :
    WellFormed (entryProgForBody Captured.program 1) { args := args } := by
  have ⟨a, b, c, e, ha, hb, hc⟩ := threeArgs rfl valid
  subst e
  have ⟨i, ei⟩ := enumArg rfl ha
  have ⟨j, ej⟩ := enumArg rfl hb
  have ⟨k, ek⟩ := enumArg rfl hc
  subst ei
  subst ej
  subst ek
  have ⟨phase, hp⟩ := phaseOfLt i.val i.isLt
  have ⟨seen, hs⟩ := seenOfLt j.val j.isLt
  have ⟨to, ht⟩ := phaseOfLt k.val k.isLt
  have run := becomesExec phase seen to
  rw [hp, hs, ht] at run
  exact wfOf run

theorem wfReports (args : List Val) (valid : ValidEntryArgs Captured.body_2 args) :
    WellFormed (entryProgForBody Captured.program 2) { args := args } := by
  have ⟨a, b, c, e, ha, hb, hc⟩ := threeArgs rfl valid
  subst e
  have ⟨i, ei⟩ := enumArg rfl ha
  have ⟨j, ej⟩ := enumArg rfl hb
  have ⟨k, ek⟩ := enumArg rfl hc
  subst ei
  subst ej
  subst ek
  have ⟨phase, hp⟩ := phaseOfLt i.val i.isLt
  have ⟨seen, hs⟩ := seenOfLt j.val j.isLt
  have ⟨report, hr⟩ := reportOfLt k.val k.isLt
  have run := reportsExec phase seen report
  rw [hp, hs, hr] at run
  exact wfOf run

theorem wfPhaseHelper (index : Nat) (body : Body) (E : EnumTy)
    (params : (body.locals.drop 1).take body.argumentCount = [.enum E])
    (runs : ∀ phase : Phase, execProg (entryProgForBody Captured.program index) 200
      { args := [.enumVal E phase.variant] } (fun _ => True))
    (count : E.discriminants.length = 3)
    (args : List Val) (valid : ValidEntryArgs body args) :
    WellFormed (entryProgForBody Captured.program index) { args := args } := by
  have ⟨v, e, hv⟩ := oneArg params valid
  subst e
  have ⟨i, ei⟩ := enumArg rfl hv
  subst ei
  have ⟨phase, hp⟩ := phaseOfLt i.val (count ▸ i.isLt)
  have run := runs phase
  rw [hp] at run
  exact wfOf run

theorem wfReportHelper (index : Nat) (body : Body) (E : EnumTy)
    (params : (body.locals.drop 1).take body.argumentCount = [.enum E])
    (runs : ∀ report : Report, execProg (entryProgForBody Captured.program index) 200
      { args := [.enumVal E report.variant] } (fun _ => True))
    (count : E.discriminants.length = 3)
    (args : List Val) (valid : ValidEntryArgs body args) :
    WellFormed (entryProgForBody Captured.program index) { args := args } := by
  have ⟨v, e, hv⟩ := oneArg params valid
  subst e
  have ⟨i, ei⟩ := enumArg rfl hv
  subst ei
  have ⟨report, hr⟩ := reportOfLt i.val (count ▸ i.isLt)
  have run := runs report
  rw [hr] at run
  exact wfOf run

public theorem verify : Expected.claim := by
  refine ⟨rfl, rfl, rfl, rfl, rfl, rfl, ?_, law⟩
  intro index body found
  match index, found with
  | 0, found =>
    cases found
    exact ⟨rfl, rfl, fun args valid _ => wfOwed args valid⟩
  | 1, found =>
    cases found
    exact ⟨rfl, rfl, fun args valid _ => wfBecomes args valid⟩
  | 2, found =>
    cases found
    exact ⟨rfl, rfl, fun args valid _ => wfReports args valid⟩
  | 3, found =>
    cases found
    exact ⟨rfl, rfl, fun args valid _ =>
      wfPhaseHelper 3 _ _ rfl (fun phase => by cases phase <;> exact True.intro) rfl args valid⟩
  | 4, found =>
    cases found
    exact ⟨rfl, rfl, fun args valid _ =>
      wfPhaseHelper 4 _ _ rfl (fun phase => by cases phase <;> exact True.intro) rfl args valid⟩
  | 5, found =>
    cases found
    exact ⟨rfl, rfl, fun args valid _ =>
      wfPhaseHelper 5 _ _ rfl (fun phase => by cases phase <;> exact True.intro) rfl args valid⟩
  | 6, found =>
    cases found
    exact ⟨rfl, rfl, fun args valid _ =>
      wfReportHelper 6 _ _ rfl (fun report => by cases report <;> exact True.intro) rfl args valid⟩
  | 7, found =>
    cases found
    exact ⟨rfl, rfl, fun args valid _ =>
      wfReportHelper 7 _ _ rfl (fun report => by cases report <;> exact True.intro) rfl args valid⟩
  | 8, found =>
    cases found
    exact ⟨rfl, rfl, fun args valid _ =>
      wfReportHelper 8 _ _ rfl (fun report => by cases report <;> exact True.intro) rfl args valid⟩
  | _ + 9, found => cases found

end Proof
