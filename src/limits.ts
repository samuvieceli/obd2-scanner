/**
 * One table of limits for every screen (Revisão Geral D-4): live
 * diagnosis, battery test, check before the road, pre-purchase and trips
 * give the same verdict for the same reading. The numbers are those of the
 * live diagnosis (`crates/obd-core/src/interpret.rs`); change both together.
 */

/** Engine running by its RPM (same as the live diagnosis). */
export const ENGINE_RUNNING_RPM = 400;

/** Battery and alternator, in volts. */
export const VOLTS = {
  /** Engine off: above this the battery still has the "surface charge" of the last drive. */
  restSurface: 12.9,
  /** Engine off: charged from here up. */
  restGood: 12.4,
  /** Engine off: below this, discharged. */
  restLow: 12.0,
  /**
   * The rest limits above are for a battery with nothing drawing current.
   * With the ignition on, control units and the fuel pump pull it down by
   * about this much: rest values read that way use limits this much lower.
   */
  restIgnitionDrop: 0.2,
  /** Lowest point while cranking: fine from here up. */
  crankGood: 10.0,
  /** Lowest point while cranking: below this, a weak battery. */
  crankLow: 9.6,
  /** Engine running: normal charging from here up. */
  chargeGood: 13.2,
  /** Engine running: between this and chargeGood, smart charging (normal in many recent cars). Below, not charging. */
  chargeLow: 12.6,
  /** Engine running: above this, a little high (warning). */
  chargeHigh: 15.0,
  /** Engine running: above this, overcharge (problem). */
  chargeOver: 15.5,
};

/**
 * Right after a start the alternator recharges what the starter used and
 * can read about 15 V for a while: no charging verdict before this.
 */
export const CHARGE_SETTLE_S = 20;

/** Coolant, in °C. 105 °C is common in traffic. */
export const COOLANT = {
  /** Hot: warning (live: 10 s at or above it). */
  hot: 108,
  /** Overheating: problem (live: 5 s at or above it). */
  overheat: 115,
  /** Pre-purchase: above this before the start, the engine was warmed up
   *  before the visit (hides hard starts and a rough cold idle). */
  warmStart: 50,
};
