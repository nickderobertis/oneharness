/* Generated from oneharness-core. Do not edit. */

export type CheckOutcome = ("pass" | "fail") | "error";
export type ExportOutcome = "pass" | "fail";

export interface ExportVerdict {
  checks: CheckVerdict[];
  verdict: ExportOutcome;
}
/**
 * One check's classification: its configured name and outcome, never its output.
 */
export interface CheckVerdict {
  name: string;
  verdict: CheckOutcome;
}
