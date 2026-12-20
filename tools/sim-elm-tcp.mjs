import net from "node:net";

/**
 * Synthetic ELM327 + vehicle simulator over a local TCP socket (`127.0.0.1`),
 * used by `tools/qa-simulacao.mjs` to exercise Wi-Fi, real-car profiles,
 * recordings, Markdown exports, MAP-only flows and dropouts without hardware.
 */

export function encodeSupported(base, ids) {
  let mask = 0;
  for (const id of ids) {
    if (id > base && id <= base + 0x20) {
      const bit = 32 - (id - base);
      mask |= 1 << bit;
    }
  }
  return [
    (mask >>> 24) & 0xff,
    (mask >>> 16) & 0xff,
    (mask >>> 8) & 0xff,
    mask & 0xff,
  ];
}

export function encodeDtc(code) {
  const letters = { P: 0, C: 1, B: 2, U: 3 };
  const l = letters[code[0].toUpperCase()];
  const d1 = parseInt(code[1], 4);
  const d2 = parseInt(code[2], 16);
  const b = parseInt(code.slice(3, 5), 16);
  return [(l << 6) | (d1 << 4) | d2, b];
}

export function createCarState(scenario = "healthy_flex") {
  const base = {
    scenario,
    vin: "9BWAB45UXRT000123",
    tcmVin: "9BWAB45UXRT000123",
    calId: "SIMCAL-HEALTHY01",
    ecuName: "ECM-FlexSim",
    supportedPids: [
      0x01, 0x03, 0x04, 0x05, 0x06, 0x07, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10,
      0x11, 0x14, 0x15, 0x1c, 0x1f, 0x20, 0x21, 0x2f, 0x30, 0x31, 0x33, 0x3c,
      0x40, 0x42, 0x44, 0x46, 0x49, 0x4e, 0x51, 0x52, 0x5c, 0x5e, 0x60, 0x80,
      0xa0, 0xa6,
    ],
    storedDtcs: [],
    pendingDtcs: [],
    permanentDtcs: [],
    distanceSinceClear: 4200,
    warmupsSinceClear: 95,
    minutesSinceClear: 3100,
    milKm: 0,
    odometerKm: 32100.5,
    engineOff: false,
    rpm: 850,
    speed: 0,
    load: 22,
    throttle: 13,
    coolant: 88,
    intakeTemp: 31,
    oilTemp: 92,
    maf: 3.1,
    map: 33,
    baro: 101,
    timing: 12,
    stft: 1.5,
    ltft: 2.0,
    o2Up: 0.45,
    o2Down: 0.72,
    fuelLevel: 68,
    ethanolPct: 32,
    fuelTypeCode: 0x09,
    voltage: 14.1,
    fuelRateLh: 0.9,
    catalystTemp: 580,
    incompleteMonitors: [],
    latencyMs: 5,
    chunkBytes: 0,
    noDataPids: new Set(),
    dropAfterCommands: 0,
    commandsHandled: 0,
    refuseResponseCount: false,
    quirky: false,
    dynamicDrive: true,
    startTime: Date.now(),
    crankedAt: 0,
  };

  if (scenario === "trouble_map_only") {
    base.vin = "93HFA16808Z123456";
    base.tcmVin = "93HFA16808Z123456";
    base.calId = "37805-RNA-A540";
    base.supportedPids = [
      0x01, 0x03, 0x04, 0x05, 0x06, 0x07, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f,
      0x11, 0x14, 0x15, 0x1c, 0x1f, 0x20, 0x21, 0x2f, 0x30, 0x31, 0x33,
      0x40, 0x42, 0x46, 0x4e, 0x51, 0x60, 0x80, 0xa0, 0xa6,
    ];
    base.storedDtcs = ["P0301", "P0171", "P1320"];
    base.pendingDtcs = ["P0128"];
    base.permanentDtcs = ["P0420"];
    base.coolant = 115;
    base.voltage = 11.4;
    base.ltft = 24.5;
    base.stft = 12.0;
    base.fuelTypeCode = 0x01;
    base.odometerKm = 98500.2;
    base.milKm = 412;
    base.incompleteMonitors = ["catalyst", "o2_sensor"];
    base.dynamicDrive = false;
    base.rpm = 1800;
    base.speed = 54;
    base.map = 58;
  } else if (scenario === "maquiado_flaky") {
    base.vin = "9BWZZZ377VT004251";
    base.tcmVin = "9BWZZZ377VT999999";
    base.storedDtcs = [];
    base.pendingDtcs = ["P0420"];
    base.permanentDtcs = ["P0420"];
    base.distanceSinceClear = 12;
    base.warmupsSinceClear = 2;
    base.minutesSinceClear = 20;
    base.incompleteMonitors = ["catalyst", "evap_system", "o2_sensor"];
    base.odometerKm = 145000;
    base.latencyMs = 30;
    base.chunkBytes = 4;
    base.noDataPids = new Set([0x5c, 0x46]);
    base.quirky = true;
    base.refuseResponseCount = true;
    base.dynamicDrive = false;
    base.rpm = 820;
    base.speed = 0;
    base.voltage = 12.95;
  }
  return base;
}

export async function startElmSimulator(state) {
  const sockets = new Set();
  const server = net.createServer((socket) => {
    sockets.add(socket);
    socket.on("error", () => {});
    socket.on("close", () => sockets.delete(socket));
    let echo = true;
    let spaces = true;
    let linefeeds = true;
    let headers = false;
    let header = "7DF";
    let protocol = "0";
    let savedProtocol = "0";
    let searched = false;
    let buf = "";

    const hex = (bytes) =>
      bytes
        .map((b) => b.toString(16).toUpperCase().padStart(2, "0"))
        .join(spaces ? " " : "");

    const formatAnswer = (addr, payload) => {
      if (!headers) {
        if (payload.length <= 7) return [hex(payload)];
        const lines = [payload.length.toString(16).toUpperCase().padStart(3, "0")];
        let idx = 0;
        let rest = payload;
        const first = rest.slice(0, 6);
        lines.push(`${idx}: ${hex(first)}`);
        rest = rest.slice(6);
        while (rest.length > 0) {
          idx = (idx + 1) % 16;
          const chunk = rest.slice(0, 7);
          while (chunk.length < 7) chunk.push(0x00);
          lines.push(`${idx.toString(16).toUpperCase()}: ${hex(chunk)}`);
          rest = rest.slice(7);
        }
        return lines;
      }
      if (payload.length <= 7) {
        return [`${addr} ${hex([payload.length, ...payload])}`];
      }
      const lines = [];
      const len = payload.length;
      lines.push(`${addr} ${hex([0x10 | (len >> 8), len & 0xff, ...payload.slice(0, 6)])}`);
      let rest = payload.slice(6);
      let idx = 1;
      while (rest.length > 0) {
        const chunk = rest.slice(0, 7);
        while (chunk.length < 7) chunk.push(0x00);
        lines.push(`${addr} ${hex([0x20 | (idx % 16), ...chunk])}`);
        rest = rest.slice(7);
        idx++;
      }
      return lines;
    };

    const currentSnapshot = () => {
      const elapsed = (Date.now() - state.startTime) / 1000;
      const s = { ...state };
      if (state.engineOff) {
        s.rpm = 0;
        s.speed = 0;
        s.maf = 0;
        s.load = 0;
        s.fuelRateLh = 0;
        s.voltage = 12.48;
        return s;
      }
      if (state.crankedAt && Date.now() - state.crankedAt < 1200) {
        s.rpm = 230;
        s.speed = 0;
        s.voltage = 10.4;
        return s;
      }
      if (state.dynamicDrive) {
        const cyc = elapsed % 40;
        if (cyc < 8) {
          s.speed = 0;
          s.rpm = 820 + Math.sin(elapsed * 2) * 20;
          s.load = 21;
          s.throttle = 12;
        } else if (cyc < 20) {
          s.speed = ((cyc - 8) / 12) * 84;
          s.rpm = 1600 + (s.speed % 28) * 65;
          s.load = 64;
          s.throttle = 40;
        } else if (cyc < 32) {
          s.speed = 84 + Math.sin(elapsed) * 2;
          s.rpm = s.speed * 30;
          s.load = 34;
          s.throttle = 19;
        } else {
          s.speed = ((40 - cyc) / 8) * 84;
          s.rpm = Math.max(820, 950 + s.speed * 22);
          s.load = 8;
          s.throttle = 10;
        }
        s.maf = Math.max(0.4, (s.rpm * s.load) / 100 * 0.0166 + 0.4);
        s.fuelRateLh = s.load < 10 ? 0 : s.maf * 0.33;
        s.map = 30 + s.load * 0.7;
        s.o2Up = 0.45 + 0.35 * Math.sin(elapsed * 5);
        s.o2Down = 0.72 + 0.03 * Math.sin(elapsed);
        s.coolant = Math.min(90, 45 + elapsed * 0.9);
      }
      return s;
    };

    const pidBytes = (pid, snap) => {
      if (state.noDataPids.has(pid)) return null;
      const u8 = (v) => Math.max(0, Math.min(255, Math.round(v)));
      const u16 = (v) => {
        const n = Math.max(0, Math.min(65535, Math.round(v)));
        return [(n >> 8) & 0xff, n & 0xff];
      };
      const pct = (v) => u8((v * 255) / 100);
      const trim = (v) => u8(((v + 100) * 128) / 100);

      if ([0x00, 0x20, 0x40, 0x60, 0x80, 0xa0].includes(pid)) {
        return encodeSupported(pid, state.supportedPids);
      }
      if (!state.supportedPids.includes(pid)) return null;
      switch (pid) {
        case 0x01: {
          const mil = state.storedDtcs.length > 0 ? 0x80 : 0x00;
          const a = mil | Math.min(127, state.storedDtcs.length);
          const inc = new Set(state.incompleteMonitors);
          let b = 0x07;
          if (inc.has("misfire")) b |= 0x10;
          if (inc.has("fuel_system")) b |= 0x20;
          if (inc.has("components")) b |= 0x40;
          const c = 0b0110_0101;
          let d = 0;
          if (inc.has("catalyst")) d |= 1 << 0;
          if (inc.has("evap_system")) d |= 1 << 2;
          if (inc.has("o2_sensor")) d |= 1 << 5;
          if (inc.has("o2_heater")) d |= 1 << 6;
          return [a, b, c, d];
        }
        case 0x03:
          return [snap.coolant < 60 ? 1 : snap.load < 10 ? 4 : 2, 0];
        case 0x04:
          return [pct(snap.load)];
        case 0x05:
          return [u8(snap.coolant + 40)];
        case 0x06:
          return [trim(snap.stft)];
        case 0x07:
          return [trim(snap.ltft)];
        case 0x0b:
          return [u8(snap.map)];
        case 0x0c:
          return u16(snap.rpm * 4);
        case 0x0d:
          return [u8(snap.speed)];
        case 0x0e:
          return [u8((snap.timing + 64) * 2)];
        case 0x0f:
          return [u8(snap.intakeTemp + 40)];
        case 0x10:
          return u16(snap.maf * 100);
        case 0x11:
          return [pct(snap.throttle)];
        case 0x14:
          return [u8(snap.o2Up * 200), trim(snap.stft)];
        case 0x15:
          return [u8(snap.o2Down * 200), 0xff];
        case 0x1c:
          return [0x1d];
        case 0x1f:
          return u16((Date.now() - state.startTime) / 1000);
        case 0x21:
          return u16(state.storedDtcs.length > 0 ? state.milKm : 0);
        case 0x2f:
          return [pct(snap.fuelLevel)];
        case 0x30:
          return [u8(state.warmupsSinceClear)];
        case 0x31:
          return u16(state.distanceSinceClear);
        case 0x33:
          return [u8(snap.baro)];
        case 0x3c:
          return u16((snap.catalystTemp + 40) * 10);
        case 0x42:
          return u16(snap.voltage * 1000);
        case 0x44:
          return u16(32768);
        case 0x46:
          return [u8(26 + 40)];
        case 0x49:
          return [pct(Math.max(15, snap.throttle))];
        case 0x4e:
          return u16(state.minutesSinceClear);
        case 0x51:
          return [state.fuelTypeCode];
        case 0x52:
          return [pct(state.ethanolPct)];
        case 0x5c:
          return [u8(snap.oilTemp + 40)];
        case 0x5e:
          return u16(snap.fuelRateLh * 20);
        case 0xa6: {
          const val = Math.round(state.odometerKm * 10);
          return [
            (val >>> 24) & 0xff,
            (val >>> 16) & 0xff,
            (val >>> 8) & 0xff,
            val & 0xff,
          ];
        }
        default:
          return null;
      }
    };

    const handleCommand = (raw) => {
      const cmd = raw.replace(/\s+/g, "").toUpperCase();
      if (!cmd) return [];
      state.commandsHandled++;
      if (state.dropAfterCommands > 0 && state.commandsHandled >= state.dropAfterCommands) {
        socket.destroy();
        return null;
      }
      if (cmd.startsWith("AT")) {
        const at = cmd.slice(2);
        if (at === "Z" || at === "WS") {
          headers = false;
          header = "7DF";
          echo = true;
          spaces = true;
          linefeeds = true;
          searched = false;
          protocol = savedProtocol;
          return ["", "ELM327 v1.5"];
        }
        if (at === "I") return ["ELM327 v1.5"];
        if (at === "@1") return ["OBDII to RS232 Interpreter"];
        if (at === "E0") { if (!state.quirky) echo = false; return ["OK"]; }
        if (at === "E1") { echo = true; return ["OK"]; }
        if (at === "S0") { if (!state.quirky) spaces = false; return ["OK"]; }
        if (at === "S1") { spaces = true; return ["OK"]; }
        if (at === "L0") { linefeeds = false; return state.quirky ? [] : ["OK"]; }
        if (at === "L1") { linefeeds = true; return ["OK"]; }
        if (at === "H0" || at === "H1") { headers = at === "H1"; return ["OK"]; }
        if (at.startsWith("SH")) { header = at.slice(2); return ["OK"]; }
        if (at === "DPN") return [protocol === "0" || protocol.startsWith("A") ? "A6" : "6"];
        if (at === "DP") return [protocol === "0" || protocol.startsWith("A") ? "AUTO, ISO 15765-4 (CAN 11/500)" : "ISO 15765-4 (CAN 11/500)"];
        if (at === "RV") return [`${(currentSnapshot().voltage + 0.05).toFixed(1)}V`];
        if (at === "PPS") return ["00:FF F  01:FF F  02:FF F  03:32 F"];
        if (at === "IGN") return state.quirky ? ["?"] : ["ON"];
        if (at.startsWith("SP") || at.startsWith("TP")) {
          const p = at.slice(2);
          if (p) {
            if (at.startsWith("SP")) savedProtocol = p;
            protocol = p;
            searched = false;
          }
          return ["OK"];
        }
        if (["AL", "CAF1", "CAF0", "R1", "FCSM0", "BD", "D0", "V0", "JE", "FE", "CSM1", "CEA", "SS", "CRA", "AR", "KW0", "AT1", "AT2"].includes(at)) {
          if (state.quirky && ["AT1", "AT2", "AR", "KW0"].includes(at)) return ["?"];
          return ["OK"];
        }
        if (/^(AT|ST|SP|TP|CRA|FCS|H|D|CAF|PC)/.test(at)) return ["OK"];
        return ["?"];
      }

      let reqHex = cmd;
      let count = null;
      if (cmd.length % 2 === 1) {
        if (state.quirky || state.refuseResponseCount) return ["?"];
        count = parseInt(cmd.slice(-1), 16);
        reqHex = cmd.slice(0, -1);
        if (!count || Number.isNaN(count)) return ["?"];
      }
      if (!/^[0-9A-F]+$/.test(reqHex)) return ["?"];
      const req = [];
      for (let i = 0; i < reqHex.length; i += 2) {
        req.push(parseInt(reqHex.slice(i, i + 2), 16));
      }

      const prefix = [];
      if (!searched) {
        searched = true;
        if (state.quirky) prefix.push("SEARCHING...");
      }

      const h = header.toUpperCase();
      const functional = h === "7DF" || h.endsWith("DB33F1");
      const toEngine = functional || h === "7E0" || h.endsWith("DA10F1");
      const toTcm = functional || h === "7E1" || h.endsWith("DA18F1");

      const snap = currentSnapshot();
      const lines = [];

      if (toEngine) {
        let resp = null;
        const mode = req[0];
        if (mode === 0x01 && req.length >= 2) {
          const out = [0x41];
          for (const pid of req.slice(1, 7)) {
            const d = pidBytes(pid, snap);
            if (d) out.push(pid, ...d);
          }
          if (out.length > 1) resp = out;
        } else if (mode === 0x02 && req.length >= 2) {
          const pid = req[1];
          if (state.storedDtcs.length > 0) {
            if (pid === 0x00) {
              resp = [0x42, 0x00, 0x00, ...encodeSupported(0, [0x02, 0x04, 0x05, 0x0c, 0x0d])];
            } else if (pid === 0x02) {
              resp = [0x42, 0x02, 0x00, ...encodeDtc(state.storedDtcs[0])];
            } else {
              const d = pidBytes(pid, snap);
              if (d) resp = [0x42, pid, 0x00, ...d];
            }
          } else if (pid === 0x02) {
            resp = [0x42, 0x02, 0x00, 0x00, 0x00];
          }
        } else if (mode === 0x03 || mode === 0x07 || mode === 0x0a) {
          const list = mode === 0x03 ? state.storedDtcs : mode === 0x07 ? state.pendingDtcs : state.permanentDtcs;
          const out = [mode + 0x40, list.length];
          for (const c of list) out.push(...encodeDtc(c));
          resp = out;
        } else if (mode === 0x04) {
          state.storedDtcs = [];
          state.pendingDtcs = [];
          state.distanceSinceClear = 0;
          state.warmupsSinceClear = 0;
          state.minutesSinceClear = 0;
          resp = [0x44];
        } else if (mode === 0x09 && req.length >= 2) {
          if (req[1] === 0x00) {
            resp = [0x49, 0x00, ...encodeSupported(0, [0x02, 0x04, 0x0a])];
          } else if (req[1] === 0x02) {
            resp = [0x49, 0x02, 0x01, ...Buffer.from(state.vin, "ascii")];
          } else if (req[1] === 0x04) {
            const cal = Buffer.from(state.calId.padEnd(16, "\0").slice(0, 16), "ascii");
            resp = [0x49, 0x04, 0x01, ...cal];
          } else if (req[1] === 0x0a) {
            const name = Buffer.from(state.ecuName.padEnd(20, "\0").slice(0, 20), "ascii");
            resp = [0x49, 0x0a, 0x01, ...name];
          }
        } else if (mode === 0x22 && req.length === 3) {
          if (req[1] === 0xf1 && req[2] === 0x90) {
            resp = [0x62, 0xf1, 0x90, ...Buffer.from(state.vin, "ascii")];
          } else {
            resp = [0x7f, 0x22, 0x31];
          }
        }
        if (resp) lines.push(...formatAnswer("7E8", resp));
      }

      if (toTcm && (!functional || (req[0] === 0x01 && req[1] === 0x00))) {
        let resp = null;
        if (req[0] === 0x01 && req[1] === 0x00) {
          resp = [0x41, 0x00, ...encodeSupported(0, [0x05, 0x0c, 0x0d])];
        } else if (req[0] === 0x09 && req[1] === 0x02) {
          resp = [0x49, 0x02, 0x01, ...Buffer.from(state.tcmVin, "ascii")];
        } else if (req[0] === 0x09 && req[1] === 0x0a) {
          resp = [0x49, 0x0a, 0x01, ...Buffer.from("TCM-Transmission".padEnd(20, "\0"), "ascii")];
        }
        if (resp) lines.push(...formatAnswer("7E9", resp));
      }

      if (lines.length === 0) lines.push("NO DATA");
      const out = count ? lines.slice(0, count) : lines;
      return [...prefix, ...out];
    };

    const writeChunked = async (text) => {
      if (state.latencyMs > 0) {
        await new Promise((r) => setTimeout(r, state.latencyMs));
      }
      if (socket.destroyed) return;
      const data = Buffer.from(text, "utf8");
      if (state.chunkBytes > 0) {
        for (let i = 0; i < data.length; i += state.chunkBytes) {
          if (socket.destroyed) return;
          socket.write(data.subarray(i, i + state.chunkBytes));
          await new Promise((r) => setTimeout(r, 2));
        }
      } else {
        socket.write(data);
      }
    };

    let queue = Promise.resolve();
    socket.on("data", (chunk) => {
      buf += chunk.toString("utf8");
      while (true) {
        const cr = buf.indexOf("\r");
        const lf = buf.indexOf("\n");
        const idx = cr >= 0 && lf >= 0 ? Math.min(cr, lf) : Math.max(cr, lf);
        if (idx < 0) break;
        const rawCmd = buf.slice(0, idx);
        buf = buf.slice(idx + 1);
        if (rawCmd.length === 0) continue;
        queue = queue
          .then(async () => {
            const lines = handleCommand(rawCmd);
            if (lines === null) return;
            const eol = linefeeds ? "\r\n" : "\r";
            let out = "";
            if (echo) out += rawCmd + eol;
            for (const line of lines) out += line + eol;
            out += ">";
            await writeChunked(out);
          })
          .catch(() => {});
      }
    });
  });

  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const addr = server.address();
  return {
    port: addr.port,
    close: async () => {
      for (const s of sockets) s.destroy();
      await new Promise((resolve) => server.close(resolve));
    },
    dropConnections: () => {
      for (const s of sockets) s.destroy();
    },
  };
}
