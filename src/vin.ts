/** VIN in upper case without formatting, or null for invalid or blank answers. */
export function normalizeVin(text: string | null | undefined): string | null {
  const vin = text?.toUpperCase().replace(/[\s-]/g, "");
  // A control unit with no VIN stored may answer with 17 zeros or Fs.
  return vin && /^[A-HJ-NPR-Z0-9]{17}$/.test(vin) && !/^(.)\1{16}$/.test(vin) ? vin : null;
}

/**
 * What a VIN read after a reconnection says about the car: the `same` one,
 * a `changed` one (both VINs known and different), `identified` (none was
 * known before) or `unknown` (the car gave no usable VIN: nothing can be told).
 */
export function vehicleChange(previous: string | null | undefined, next: string | null | undefined): "same" | "changed" | "identified" | "unknown" {
  const after = normalizeVin(next);
  if (!after) return "unknown";
  const before = normalizeVin(previous);
  if (!before) return "identified";
  return before === after ? "same" : "changed";
}
