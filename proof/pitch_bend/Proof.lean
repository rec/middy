module
prelude
public import Expected
import Anneal.MirSymExec
import Anneal.AiPcc.MirPcc

namespace Proof
open Trusted.MirAst Trusted.MirSemantics
open Anneal.MirWp Anneal.MirSymExec Anneal.MirTotal Anneal.AiPcc

-- Symbolically execute each captured body once. The proof of 'run' requires
-- an actual scalar return, so a failed execution cannot supply a result.
private noncomputable def decoder : List SymVal :=
  [.scalar (.var 0 .i8 false), .scalar (.var 1 .i8 false)]

private noncomputable def encoder : List SymVal := [.scalar (.var 0 .i32 true)]

private noncomputable def output (body : Body) (args : List SymVal) : SymScalar :=
  match symRunSteps body 32 (symEntry body args) with
  | .ret (.scalar s) => s
  | _ => .var 0 .i8 false

private noncomputable def pair (lo hi : Nat) : SymEnv :=
  fun i => .scalar (Spec.byte (if i = 0 then lo else hi))

private noncomputable def single (wire : Nat) : SymEnv :=
  fun _ => .scalar (Spec.bend wire)

private def same (a b : ScalarVal) : Bool :=
  intWidthBeqComp a.width b.width && boolBeqComp a.signed b.signed &&
    bv128BeqComp a.bits b.bits

private theorem equal {a b : ScalarVal} (h : same a b = true) : a = b := by
  cases a with
  | mk w s x =>
    cases b with
    | mk w' s' y =>
      change (intWidthBeqComp w w' && boolBeqComp s s' && bv128BeqComp x y) = true at h
      rw [Bool.and_eq_true, Bool.and_eq_true, intWidthBeqComp_eq, boolBeqComp_eq,
        Anneal.MirWp.IntWidth.beq_iff, bv128BeqComp_iff] at h
      let ⟨⟨hw, hs⟩, hx⟩ := h
      have he : s = s' := eq_of_beq hs
      subst hw
      subst he
      subst hx
      rfl

private noncomputable def check (hi lo : Nat) : Bool :=
  let wire := lo + 128 * hi
  same ((output Captured.body_0 decoder).eval (pair lo hi)) (Spec.bend wire) &&
  same ((output Captured.body_1 encoder).eval (single wire)) (Spec.byte hi) &&
  same ((output Captured.body_2 encoder).eval (single wire)) (Spec.byte lo)

-- Check one row of 128 low bytes at a time in the Lean kernel.
private theorem extend {n : Nat} (last : natAllFrom 0 128 (check n) = true)
    (prev : ∀ i, i < n → natAllFrom 0 128 (check i) = true) :
    ∀ i, i < n.succ → natAllFrom 0 128 (check i) = true := by
  intro i hi
  cases Nat.eq_or_lt_of_le (Nat.le_of_lt_succ hi) with
  | inl eq => exact eq.symm ▸ last
  | inr lt => exact prev i lt

set_option maxHeartbeats 32000000 in
set_option maxRecDepth 8192 in
private theorem rows : ∀ hi, hi < 128 → natAllFrom 0 128 (check hi) = true := by
  repeat (refine extend ?_ ?_; rfl)
  exact fun n h => False.elim (Nat.not_lt_zero n h)

private theorem run {id : Nat} {body : Body} {args : List SymVal} {env : SymEnv}
    {inputs : List Val} {expected : ScalarVal}
    (found : Trusted.MirSemantics.getElem? Captured.program.bodies id = some body)
    (admitted : BodyStaticAdmitted Captured.program body = true)
    (leaf : bodyHasAnyCall body = false)
    (executed : symRunSteps body 32 (symEntry body args) = .ret (.scalar (output body args)))
    (values : args.map (SymVal.eval env) = inputs)
    (valid : ValidEntryArgs body inputs)
    (result : same ((output body args).eval env) expected = true) :
    Spec.returns Captured.program id inputs expected := by
  have matched : ValidEntryArgs body (args.map (SymVal.eval env)) := by
    rw [values]
    exact valid
  have h := symRunSteps_entry_behavior found admitted env matched executed leaf
  rw [values] at h
  have eq := congrArg Val.scalar (equal result)
  change (SymVal.scalar (output body args)).eval env = Val.scalar expected at eq
  rw [eq] at h
  exact ⟨h.2.2.2.2, h.2.2.2.1, h.2.2.1⟩

private theorem byteValid (n : Nat) :
    checkVal (.scalar (Spec.byte n)) (.int .i8 false) = true :=
  checkVal_int_iff.mpr ⟨_, rfl, truncateBits_idem .i8 _⟩

private theorem bendValid (n : Nat) :
    checkVal (.scalar (Spec.bend n)) (.int .i32 true) = true :=
  checkVal_int_iff.mpr ⟨_, rfl, truncateBits_idem .i32 _⟩

private theorem roundTrip (lo hi : Nat) (l : lo < 128) (h : hi < 128) :
    Spec.roundTrip Captured.program (lo + 128 * hi) lo hi := by
  have ok : check hi lo = true := natAllFrom_sound (rows hi h) (Nat.zero_le lo) l
  unfold check at ok
  rw [Bool.and_eq_true, Bool.and_eq_true] at ok
  let wire := lo + 128 * hi
  have input : decoder.map (SymVal.eval (pair lo hi)) =
      [.scalar (Spec.byte lo), .scalar (Spec.byte hi)] := by
    dsimp only [decoder, List.map, SymVal.eval]
    rw [symScalar_var_eval (env := pair lo hi) (id := 0) (byteValid lo),
        symScalar_var_eval (env := pair lo hi) (id := 1) (byteValid hi)]
    <;> rfl
  have signed : encoder.map (SymVal.eval (single wire)) = [.scalar (Spec.bend wire)] := by
    dsimp only [encoder, List.map, SymVal.eval]
    rw [symScalar_var_eval (env := single wire) (id := 0) (bendValid wire)]
    <;> rfl
  have one : checkArgsMatch [.scalar (Spec.bend wire)] [.int .i32 true] = true :=
    checkArgsMatch_cons_iff.mpr ⟨_, [], rfl, bendValid wire, rfl⟩
  have two : checkArgsMatch [.scalar (Spec.byte lo), .scalar (Spec.byte hi)]
      [.int .i8 false, .int .i8 false] = true :=
    checkArgsMatch_cons_iff.mpr ⟨_, _, rfl, byteValid lo,
      checkArgsMatch_cons_iff.mpr ⟨_, [], rfl, byteValid hi, rfl⟩⟩
  exact ⟨run (body := Captured.body_0) rfl rfl rfl rfl input two ok.1.1,
         run (body := Captured.body_1) rfl rfl rfl rfl signed one ok.1.2,
         run (body := Captured.body_2) rfl rfl rfl rfl signed one ok.2⟩

public theorem verify : Expected.claim := by
  refine ⟨rfl, rfl, rfl, rfl, rfl, rfl, ?_, ?_⟩
  · intro id body found
    cases id with
    | zero =>
      have eq : Captured.body_0 = body := Option.some.inj found
      subst body
      exact AutoProve.bodyVerified_of_autoVerifyAcyclic found rfl rfl
    | succ id =>
      cases id with
      | zero =>
        have eq : Captured.body_1 = body := Option.some.inj found
        subst body
        exact AutoProve.bodyVerified_of_autoVerifyAcyclic found rfl rfl
      | succ id =>
        cases id with
        | zero =>
          have eq : Captured.body_2 = body := Option.some.inj found
          subst body
          exact AutoProve.bodyVerified_of_autoVerifyAcyclic found rfl rfl
        | succ id => cases found
  · change Spec.correct Captured.program
    refine ⟨rfl, ?_, ?_⟩
    · intro lo hi l h
      have bound := Nat.add_le_add (Nat.le_of_lt_succ l)
        (Nat.mul_le_mul_left 128 (Nat.le_of_lt_succ h))
      exact ⟨Nat.lt_succ_of_le bound, roundTrip lo hi l h⟩
    · intro wire bound
      have l : wire % 128 < 128 := Nat.mod_lt _ (by decide)
      have h : wire / 128 < 128 := (Nat.div_lt_iff_lt_mul (by decide)).mpr bound
      have eq := Nat.mod_add_div wire 128
      refine ⟨_, _, l, h, eq.symm, ?_⟩
      have rt := roundTrip _ _ l h
      rw [eq] at rt
      exact rt

end Proof
