//! Rota do motor do programa (núcleo `obd-core`) no Onix simulado: as
//! leituras ao vivo e as da montadora vão todas pelo endereço do motor
//! (DA11F1), sem trocar de endereço a cada volta, como no teste em carro de
//! 09/12/2026 (estratégia "motor": 3,5 -> 8,4 voltas por segundo).

use std::sync::atomic::Ordering;

use obd_core::elm327::{Elm327, ElmConfig};
use obd_core::maker;
use obd_core::optimize::{self, LinkOptimization};
use obd_teste_velocidade::sim_onix::{Enviados, OnixConexao, OpcoesOnix};

const RAPIDOS: &[&str] = &["mfr_onix_boost", "mfr_onix_intake_pressure_desired"];

fn ligar(o: OpcoesOnix, perfil: bool) -> (Elm327, Enviados) {
    let (s, chave, enviados) = OnixConexao::novo(o);
    let mut elm = Elm327::new(Box::new(s), ElmConfig::default());
    elm.initialize().expect("o simulador deve iniciar");
    chave.store(true, Ordering::Relaxed);
    // O carro de verdade fala CAN 29/500 (protocolo 7).
    elm.info.protocol_number = "7".into();
    if perfil {
        let st = optimize::apply(&mut elm, LinkOptimization::OPTIMIZED).unwrap();
        assert_eq!(st.active, LinkOptimization::OPTIMIZED, "{st:?}");
    }
    enviados.lock().unwrap().clear();
    (elm, enviados)
}

fn chaves(lista: &[&str]) -> Vec<String> {
    lista.iter().map(|k| k.to_string()).collect()
}

/// Uma volta como a do programa: grupos do modo 01, depois a montadora.
fn volta(elm: &mut Elm327, mfr: &[&str]) -> Vec<(String, f64)> {
    let mut lidos = Vec::new();
    for grupo in [&[0x0C, 0x0D][..], &[0x05, 0x04, 0x11][..]] {
        for (k, v, _) in elm.read_live_pids(grupo).expect("modo 01") {
            lidos.push((k, v));
        }
    }
    for k in mfr {
        let id = maker::request_of(k).expect("chave do Onix");
        lidos.extend(maker::read(elm, id, &[k.to_string()]).expect(k));
    }
    lidos
}

/// Liga a rota como o worker: pedida pelos dados, usada depois que uma
/// leitura da montadora respondeu pelo endereço do motor.
fn ligar_rota(elm: &mut Elm327) {
    elm.set_live_route(maker::live_route(&chaves(RAPIDOS)));
    assert!(elm.live_route().is_none(), "só depois de uma resposta");
    let id = maker::request_of(RAPIDOS[0]).unwrap();
    maker::read(elm, id, &chaves(&RAPIDOS[..1])).expect("turbo");
}

fn tirar(enviados: &Enviados) -> Vec<String> {
    std::mem::take(&mut *enviados.lock().unwrap())
}

#[test]
fn o_onix_tem_rota_do_motor_e_o_demo_nao() {
    let rota = maker::live_route(&chaves(RAPIDOS)).expect("rota do Onix");
    assert_eq!(rota.header, "DA11F1");
    assert_eq!(rota.receive, "18DAF111");
    assert!(maker::live_route(&chaves(&["rpm", "speed"])).is_none());
}

#[test]
fn com_a_rota_a_volta_nao_troca_de_endereco_e_usa_o_digito() {
    let (mut elm, enviados) = ligar(OpcoesOnix::default(), true);
    ligar_rota(&mut elm);
    assert!(elm.live_route().is_some());
    // Primeiras voltas: escolhe o endereço e confere cada pedido.
    for _ in 0..3 {
        volta(&mut elm, RAPIDOS);
    }
    tirar(&enviados);
    let lidos = volta(&mut elm, RAPIDOS);
    let linhas = tirar(&enviados);
    assert!(
        linhas.iter().all(|l| !l.starts_with("AT")),
        "nenhum comando AT numa volta normal: {linhas:?}"
    );
    for pedido in ["22328A1", "2220E31", "010C0D1"] {
        assert!(linhas.iter().any(|l| l == pedido), "{pedido} em {linhas:?}");
    }
    // Mesmos valores do simulador: 0x2710/100 e 0x0032/100.
    let valor = |k: &str| lidos.iter().find(|(x, _)| x == k).map(|x| x.1);
    assert!(
        valor("mfr_onix_intake_pressure_desired").is_some(),
        "{lidos:?}"
    );
    assert!(valor("mfr_onix_boost").is_some(), "{lidos:?}");
    assert!(valor("rpm").is_some(), "{lidos:?}");
}

#[test]
fn sem_a_rota_continua_como_antes() {
    let (mut elm, enviados) = ligar(OpcoesOnix::default(), true);
    for _ in 0..2 {
        volta(&mut elm, RAPIDOS);
    }
    tirar(&enviados);
    volta(&mut elm, RAPIDOS);
    let linhas = tirar(&enviados);
    let at = linhas.iter().filter(|l| l.starts_with("ATSH")).count();
    assert!(at >= 2, "troca de endereço a cada volta: {linhas:?}");
    assert!(linhas.iter().any(|l| l == "22328A"), "{linhas:?}");
}

#[test]
fn o_cambio_troca_direto_e_volta_para_o_motor() {
    let (mut elm, enviados) = ligar(OpcoesOnix::default(), true);
    let mfr = ["mfr_onix_boost", "mfr_onix_trans_temp_2"];
    elm.set_live_route(maker::live_route(&chaves(&mfr)));
    volta(&mut elm, &mfr);
    tirar(&enviados);
    let lidos = volta(&mut elm, &mfr);
    let linhas = tirar(&enviados);
    // Câmbio, segunda leitura: 0x6E - 40 = 70 °C.
    assert!(
        lidos
            .iter()
            .any(|(k, v)| k == "mfr_onix_trans_temp_2" && *v == 70.0),
        "{lidos:?}"
    );
    assert!(
        !linhas.iter().any(|l| l == "ATSHDB33F1"),
        "do motor direto para o câmbio e de volta: {linhas:?}"
    );
    assert!(linhas.iter().any(|l| l == "ATSHDA18F1"), "{linhas:?}");
    // A volta seguinte começa voltando ao motor.
    volta(&mut elm, &mfr);
    let linhas = tirar(&enviados);
    assert_eq!(linhas[..2], ["ATSHDA11F1", "ATCRA18DAF111"], "{linhas:?}");
}

#[test]
fn grupo_que_o_motor_nao_responde_pela_rota_volta_ao_geral() {
    let o = OpcoesOnix {
        so_geral_01: &[0x11],
        ..Default::default()
    };
    let (mut elm, enviados) = ligar(o, false);
    ligar_rota(&mut elm);
    for _ in 0..2 {
        let got = elm.read_live_pids(&[0x11]).expect("pelo geral");
        assert_eq!(got.len(), 1);
        let got = elm.read_live_pids(&[0x0C, 0x0D]).expect("pela rota");
        assert_eq!(got.len(), 2);
    }
    tirar(&enviados);
    elm.read_live_pids(&[0x11]).unwrap();
    let linhas = tirar(&enviados);
    assert!(linhas.iter().any(|l| l == "ATSHDB33F1"), "{linhas:?}");
    assert!(
        elm.live_route().is_some(),
        "os outros grupos seguem pela rota"
    );
}

#[test]
fn adaptador_que_recusa_o_endereco_desliga_a_rota() {
    let o = OpcoesOnix {
        at_falha_a_cada: Some(1),
        ..Default::default()
    };
    let (mut elm, _) = ligar(o, false);
    elm.set_live_route(maker::live_route(&chaves(RAPIDOS)));
    // Com o adaptador recusando o endereço, a leitura da montadora falha e
    // a rota nem chega a ser usada.
    let id = maker::request_of(RAPIDOS[0]).unwrap();
    assert!(maker::read(&mut elm, id, &chaves(&RAPIDOS[..1])).is_err());
    assert!(elm.live_route().is_none());
    // O simulador só fala CAN 11 bits depois do ATZ que desfaz o endereço,
    // então aqui só importa que a rota foi desligada.
    let _ = elm.read_live_pids(&[0x0C, 0x0D]);
    assert!(elm.live_route().is_none());
    // Não tenta de novo.
    elm.set_live_route(maker::live_route(&chaves(RAPIDOS)));
    assert!(elm.live_route().is_none());
}

#[test]
fn rota_de_29_bits_nao_vale_em_carro_de_11_bits() {
    let (mut elm, _) = ligar(OpcoesOnix::default(), false);
    elm.info.protocol_number = "6".into();
    elm.set_live_route(maker::live_route(&chaves(RAPIDOS)));
    let id = maker::request_of(RAPIDOS[0]).unwrap();
    let _ = maker::read(&mut elm, id, &chaves(&RAPIDOS[..1]));
    assert!(elm.live_route().is_none());
}

#[test]
fn carro_que_nao_responde_a_montadora_fica_no_endereco_geral() {
    // Chave do Onix no painel, mas o carro não responde ao serviço 22 pelo
    // endereço do motor (outro carro de 29 bits): nada muda no modo 01.
    let (s, chave, enviados) = OnixConexao::novo(OpcoesOnix::default());
    let mut elm = Elm327::new(Box::new(s), ElmConfig::default());
    elm.initialize().unwrap();
    chave.store(true, Ordering::Relaxed);
    elm.info.protocol_number = "7".into();
    elm.set_live_route(maker::live_route(&chaves(&["mfr_onix_ac_pressure"])));
    let id = maker::request_of("mfr_onix_ac_pressure").unwrap();
    assert!(maker::read(&mut elm, id, &chaves(&["mfr_onix_ac_pressure"])).is_err());
    assert!(elm.live_route().is_none());
    tirar(&enviados);
    elm.read_live_pids(&[0x0C, 0x0D]).unwrap();
    let linhas = tirar(&enviados);
    assert!(!linhas.iter().any(|l| l == "ATSHDA11F1"), "{linhas:?}");
}

#[test]
fn temperatura_do_cambio_1940_vem_pelo_motor_sem_trocar_de_endereco() {
    // No carro, a central do motor também responde o 22 1940 (mesmo valor).
    let id = maker::request_of("mfr_onix_trans_temp").unwrap();
    assert_eq!(maker::sender_of(id), Some(0x18DA_F111));
    let (mut elm, enviados) = ligar(OpcoesOnix::default(), true);
    let mfr = ["mfr_onix_boost", "mfr_onix_trans_temp"];
    elm.set_live_route(maker::live_route(&chaves(&mfr)));
    volta(&mut elm, &mfr[..1]);
    tirar(&enviados);
    let _ = maker::read(&mut elm, id, &chaves(&mfr[1..]));
    let linhas = tirar(&enviados);
    assert!(linhas.iter().all(|l| !l.starts_with("ATSH")), "{linhas:?}");
    assert!(linhas.iter().any(|l| l.starts_with("221940")), "{linhas:?}");
}
