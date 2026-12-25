import { useState, type ReactNode } from "react";
import type { VarStatus } from "./types";

/** How "no value" is spelled on the wire and in every text channel (SPEC.md,
 * "Nullable variables"). */
export const NULL_VALUE = "@null";

/** The empty state of a field's own control, used when "no value" is
 * unticked and there is nothing typed to go back to. */
function blankValue(v: VarStatus): string {
  if (v.type === "bool") return "false";
  if (v.type === "select") return v.choices?.[0] ?? "";
  if (v.type === "list") return "[]";
  return "";
}

/**
 * The control of a `nullable` variable: the type's ordinary control plus a
 * "no value" checkbox. Ticked, the value is `@null` and the control is not
 * shown; unticked, the last typed value comes back. Any other variable gets
 * its control unchanged.
 */
export function NullableField({
  v,
  value,
  onChange,
  children,
}: Readonly<{ v: VarStatus; value: string; onChange: (value: string) => void; children: () => ReactNode }>) {
  const [kept, setKept] = useState<string | null>(null);
  if (!v.nullable) return <>{children()}</>;
  const isNull = value === NULL_VALUE;
  return (
    <span className="nullable-field">
      {!isNull && children()}
      <label className="vars-modal-secret-save">
        <input
          type="checkbox"
          checked={isNull}
          aria-label={`${v.prompt}: no value`}
          onChange={(e) => {
            if (e.target.checked) {
              setKept(value);
              onChange(NULL_VALUE);
            } else {
              onChange(kept ?? blankValue(v));
            }
          }}
        />
        <span>no value</span>
      </label>
    </span>
  );
}
