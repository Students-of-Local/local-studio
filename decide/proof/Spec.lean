module
prelude
public import Trusted.MirSemantics

@[expose] public section

namespace Spec

open Trusted.MirAst Trusted.MirSemantics

inductive Phase where
  | idle
  | sent
  | open

inductive Seen where
  | sent
  | sentWhileBusy
  | started
  | ended
  | snapshotBusy
  | snapshotDelivered
  | snapshotWaiting
  | snapshotNeverStarted
  | rosterRunning
  | rosterIdle
  | rowGone
  | handedOverRunning
  | handedOverIdle
  | dropped

inductive Report where
  | nothing
  | finished
  | neverStarted

def Phase.variant : Phase → Nat
  | .idle => 0
  | .sent => 1
  | .open => 2

def Seen.variant : Seen → Nat
  | .sent => 0
  | .sentWhileBusy => 1
  | .started => 2
  | .ended => 3
  | .snapshotBusy => 4
  | .snapshotDelivered => 5
  | .snapshotWaiting => 6
  | .snapshotNeverStarted => 7
  | .rosterRunning => 8
  | .rosterIdle => 9
  | .rowGone => 10
  | .handedOverRunning => 11
  | .handedOverIdle => 12
  | .dropped => 13

def Report.variant : Report → Nat
  | .nothing => 0
  | .finished => 1
  | .neverStarted => 2

def bodyNamed : List Body → Nat → String → Option (Nat × Body)
  | [], _, _ => none
  | body :: rest, index, name =>
    if body.identity = name then some (index, body) else bodyNamed rest (index + 1) name

noncomputable def enumArgs (body : Body) : Nat → List Nat → List Val
  | _, [] => []
  | position, variant :: rest =>
    (match Trusted.MirSemantics.getElem? body.locals (position + 1) with
      | some (.enum ety) => Val.enumVal ety variant
      | _ => Val.unit) :: enumArgs body (position + 1) rest

def Answers (p : Program) (name : String) (variants : List Nat) (answer : Bool) : Prop :=
  ∃ index body, bodyNamed p.bodies 0 name = some (index, body) ∧
    SatisfiesPost (entryProgForBody p index) { args := enumArgs body 0 variants }
      (fun out => out = .returned ⟨.bool answer, ⟨[]⟩⟩) ∧
    Behavior (entryProgForBody p index) { args := enumArgs body 0 variants }
      (.returned ⟨.bool answer, ⟨[]⟩⟩)

def Owed (p : Program) (phase : Phase) (answer : Bool) : Prop :=
  Answers p "rust-path-v1::owed" [phase.variant] answer

def Becomes (p : Program) (phase : Phase) (seen : Seen) (to : Phase) (answer : Bool) : Prop :=
  Answers p "rust-path-v1::becomes" [phase.variant, seen.variant, to.variant] answer

def Reports (p : Program) (phase : Phase) (seen : Seen) (report : Report) (answer : Bool) : Prop :=
  Answers p "rust-path-v1::reports" [phase.variant, seen.variant, report.variant] answer

def Decided (p : Program) : Prop :=
  (∀ phase, ∃ answer, Owed p phase answer) ∧
  (∀ phase seen, ∃ to : Phase, ∀ other : Phase, Becomes p phase seen other (Nat.beq other.variant to.variant)) ∧
  (∀ phase seen, ∃ report : Report, ∀ other : Report, Reports p phase seen other (Nat.beq other.variant report.variant))

def Steps (p : Program) (phase : Phase) (seen : Seen) (next : Phase) (report : Report) : Prop :=
  Becomes p phase seen next true ∧ Reports p phase seen report true

structure World where
  runs : Bool
  external : Bool
  noticed : Bool
  level : Nat
  graceOver : Bool
  snapshotAfterGrace : Bool
  sent : Bool
  steered : Bool
  phase : Phase
  attached : Bool
  cursor : Nat
  roster : Bool
  pushLevel : Nat
  eventPushed : Bool
  rosterPushed : Bool
  seenLevel : Nat
  finished : Nat
  neverStarted : Nat

def World.initial (runs external attached : Bool) : World where
  runs := runs
  external := external
  noticed := false
  level := 0
  graceOver := false
  snapshotAfterGrace := false
  sent := false
  steered := false
  phase := .idle
  attached := attached
  cursor := 0
  roster := false
  pushLevel := 1
  eventPushed := false
  rosterPushed := false
  seenLevel := 0
  finished := 0
  neverStarted := 0

def World.tally (w : World) : Report → World
  | .nothing => w
  | .finished => { w with finished := w.finished + 1 }
  | .neverStarted => { w with neverStarted := w.neverStarted + 1 }

def World.advance (w : World) : World :=
  if w.eventPushed && w.rosterPushed then
    { w with pushLevel := w.pushLevel + 1, eventPushed := false, rosterPushed := false }
  else w

def higher (a b : Nat) : Nat := if a ≤ b then b else a

def eventAt (level : Nat) : Seen := if level = 1 then .started else .ended

def rosterAt (level : Nat) : Seen := if level = 1 then .rosterRunning else .rosterIdle

def snapshotOfSent (w : World) : Seen :=
  if w.level = 2 then .snapshotDelivered
  else if w.graceOver = true then .snapshotNeverStarted
  else .snapshotWaiting

def World.attach (w : World) : World :=
  { w with attached := true, cursor := w.level, seenLevel := higher w.seenLevel w.level, snapshotAfterGrace := w.snapshotAfterGrace || w.graceOver }

inductive Reach (p : Program) : World → Prop where
  | begin (runs : Bool) : Reach p (World.initial runs false true)
  | beginElsewhere (attached : Bool) : Reach p (World.initial true true attached)
  | send {w next report} : Reach p w → w.external = false → w.sent = false → w.attached = true →
      Steps p w.phase .sent next report →
      Reach p ({ w with sent := true, noticed := true, phase := next }.tally report)
  | steer {w next report} : Reach p w → (w.sent = true ∨ w.external = true) → w.steered = false →
      w.attached = true → w.cursor = 1 → w.level = 1 →
      Steps p w.phase .sentWhileBusy next report →
      Reach p ({ w with steered := true, phase := next }.tally report)
  | daemonStarts {w} : Reach p w → w.runs = true → (w.sent = true ∨ w.external = true) → w.level = 0 →
      Reach p { w with level := 1 }
  | daemonEnds {w} : Reach p w → w.level = 1 → Reach p { w with level := 2 }
  | graceEnds {w} : Reach p w → w.sent = true → w.graceOver = false →
      (w.runs = false ∨ 1 ≤ w.level) → Reach p { w with graceOver := true }
  | eventArrives {w next report} : Reach p w → w.pushLevel ≤ w.level → w.eventPushed = false →
      w.attached = true → w.cursor < w.pushLevel →
      Steps p w.phase (eventAt w.pushLevel) next report →
      Reach p ({ w with eventPushed := true, cursor := w.pushLevel, seenLevel := higher w.seenLevel w.pushLevel, noticed := w.noticed || Nat.beq w.pushLevel 1, phase := next }.tally report).advance
  | eventDropped {w} : Reach p w → w.pushLevel ≤ w.level → w.eventPushed = false →
      (w.attached = false ∨ w.pushLevel ≤ w.cursor) →
      Reach p { w with eventPushed := true }.advance
  | rosterArrives {w next report} : Reach p w → w.pushLevel ≤ w.level →
      w.rosterPushed = false → w.seenLevel ≤ w.pushLevel → w.attached = false →
      w.roster = !(Nat.beq w.pushLevel 1) →
      Steps p w.phase (rosterAt w.pushLevel) next report →
      Reach p ({ w with rosterPushed := true, roster := Nat.beq w.pushLevel 1, noticed := w.noticed || Nat.beq w.pushLevel 1, phase := next }.tally report).advance
  | rosterNoted {w} : Reach p w → w.pushLevel ≤ w.level → w.rosterPushed = false →
      w.seenLevel ≤ w.pushLevel → (w.attached = true ∨ w.roster = Nat.beq w.pushLevel 1) →
      Reach p { w with rosterPushed := true, roster := Nat.beq w.pushLevel 1 }.advance
  | rosterCoalesced {w} : Reach p w → w.pushLevel < w.level → w.rosterPushed = false →
      Reach p { w with rosterPushed := true }.advance
  | snapshotBusy {w next report} : Reach p w → w.level = 1 →
      Steps p w.phase .snapshotBusy next report →
      Reach p ({ w.attach with noticed := true, phase := next }.tally report)
  | snapshotOfSent {w next report} : Reach p w → w.level ≠ 1 → w.phase = .sent →
      Steps p w.phase (snapshotOfSent w) next report →
      Reach p ({ w.attach with phase := next }.tally report)
  | snapshotIdle {w seen next report} : Reach p w → w.level ≠ 1 → w.phase ≠ .sent →
      (seen = .snapshotDelivered ∨ seen = .snapshotWaiting ∨ seen = .snapshotNeverStarted) →
      Steps p w.phase seen next report →
      Reach p ({ w.attach with phase := next }.tally report)
  | detach {w} : Reach p w → w.attached = true → Owed p w.phase false → w.cursor ≠ 1 →
      Reach p { w with attached := false }

def Holds (p : Program) (w : World) : Prop :=
  w.finished + w.neverStarted ≤ 1 ∧
  (w.finished = 1 → w.level = 2) ∧
  (w.neverStarted = 1 → w.runs = false) ∧
  (w.runs = true → w.seenLevel = 2 → w.noticed = true → w.finished = 1 ∧ Owed p w.phase false) ∧
  (w.runs = true → w.level = 2 → w.pushLevel = 3 →
    (w.finished = 1 ∧ Owed p w.phase false) ∨ (w.finished = 0 ∧ Owed p w.phase true) ∨
    (w.finished = 0 ∧ w.noticed = false ∧ Owed p w.phase false)) ∧
  (w.runs = false → w.snapshotAfterGrace = true → w.neverStarted = 1 ∧ Owed p w.phase false)

def runEndsOnce (p : Program) : Prop :=
  Decided p ∧ ∀ w, Reach p w → Holds p w

def word32 (n : BitVec 32) : Val := .scalar ⟨.i32, false, BitVec.ofNat 128 n.toNat⟩

def word64 (n : BitVec 64) : Val := .scalar ⟨.i64, false, BitVec.ofNat 128 n.toNat⟩

def Returns (p : Program) (name : String) (args : List Val) (out : Val) : Prop :=
  ∃ index body, bodyNamed p.bodies 0 name = some (index, body) ∧
    SatisfiesPost (entryProgForBody p index) { args := args } (fun o => o = .returned ⟨out, ⟨[]⟩⟩) ∧
    Behavior (entryProgForBody p index) { args := args } (.returned ⟨out, ⟨[]⟩⟩)

def countsExactly (p : Program) : Prop :=
  (∀ count : BitVec 32, Returns p "rust-path-v1::counted" [word32 count]
    (.scalar ⟨.i32, false, BitVec.ofNat 128
      (if count.toNat < 4294967295 then count.toNat + 1 else count.toNat)⟩)) ∧
  (∀ best total : BitVec 64, Returns p "rust-path-v1::clears" [word64 best, word64 total]
    (.bool (decide (total.toNat < 2 * best.toNat))))

def specs : Specs := ⟨fun _ _ => True, fun p => runEndsOnce p ∧ countsExactly p⟩

end Spec

end
