/** VIN in upper case without formatting, or null for invalid or blank answers. */
export function normalizeVin(text: string | null | undefined): string | null {
  const vin = text?.toUpperCase().replace(/[\s-]/g, "");
  // A control unit with no VIN stored may answer with 17 zeros or Fs.
  return vin && /^[A-HJ-NPR-Z0-9]{17}$/.test(vin) && !/^(.)\1{16}$/.test(vin) ? vin : null;
}
