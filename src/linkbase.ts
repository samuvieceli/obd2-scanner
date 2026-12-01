// Ready-made connection profiles that come with the program: the fastest way
// to read live data measured by the project on a real adapter + car pair with
// the speed test tool (docs/TESTE-VELOCIDADE.md). Each one says what it was
// measured with, so the program only offers it for a similar adapter and car,
// and the person confirms before it is used. The check at every connection
// and the automatic return to the standard mode still apply (optimize.rs).
//
// To add one: run the test on a real car, write down the adapter (as sold and
// as it answers ATI), the protocol number, the make and model, the date and
// both rates, and keep trust "project" only for measurements made by the
// project. Never put a VIN or anything that identifies a person here.
import type { LinkRecipe } from "./linkprofile";

export const BUILT_IN_PROFILES: readonly LinkRecipe[] = [
  {
    // Speed test of 2026-12-01 on the project owner's Chevrolet Onix 2022
    // (the adapter reported CAN 29 bit 500 kbaud): COM3 at 38400 baud, engine idling, about
    // 10 thousand requests. Short groups + digit 1: 85.3 → 118.8 readings/s
    // (+39%), 13.7 ms per request, no failures.
    id: "builtin-vgate-icar-pro-2s-chevrolet-onix-2022",
    name: "Vgate iCar Pro 2S - Chevrolet Onix 2022",
    fit: { adapterName: "Vgate iCar Pro 2S", adapterVersion: "ELM327 v2.3", protocol: "7", make: "Chevrolet", model: "Onix" },
    rule: { shortGroups: true, responseCount: true },
    trust: "project",
    testedAt: Date.UTC(2026, 11, 1, 12),
    standardRate: 85.3,
    optimizedRate: 118.8,
  },
];
