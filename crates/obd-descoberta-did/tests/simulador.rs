//! A ferramenta inteira contra o Onix simulado (sem carro).

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use obd_core::elm327::{Elm327, ElmConfig};
use obd_core::safety::check_terminal_command;
use obd_descoberta_did::sim::OnixSimulado;
use obd_descoberta_did::*;

fn conectar(sim: OnixSimulado) -> Elm327 {
    let mut elm = Elm327::new(Box::new(sim), ElmConfig::default());
    elm.initialize().expect("o simulador conecta");
    elm
}

fn varrer_tudo(elm: &mut Elm327, central: Central, faixa: (u16, u16)) -> (Fim, Vec<Linha>) {
    let mut linhas = Vec::new();
    let dids = ordem(central, Some(faixa), &HashSet::new());
    let fim = varrer(
        elm,
        &mut Perguntador::novo(true),
        central,
        &dids,
        &AtomicBool::new(false),
        |l| {
            linhas.push(l.clone());
            Ok(())
        },
        |_, _| {},
    )
    .unwrap();
    (fim, linhas)
}

fn achar(linhas: &[Linha], did: u16) -> &Resultado {
    &linhas.iter().find(|l| l.did == did).unwrap().resultado
}

#[test]
fn acha_candidatas_e_identificadores_fora_das_listas() {
    let (sim, enviados) = OnixSimulado::novo();
    let mut elm = conectar(sim);
    let (fim, linhas) = varrer_tudo(&mut elm, Central::Motor, (0x7A00, 0x7A02));
    assert_eq!(fim, Fim::Terminou);
    assert_eq!(achar(&linhas, 0x005C), &Resultado::Responde(vec![0x7B]));
    assert_eq!(
        achar(&linhas, 0x0042),
        &Resultado::Responde(vec![0x31, 0x2A])
    );
    // Fora das listas do OBDb, achado só pela varredura.
    assert_eq!(
        achar(&linhas, 0x7A01),
        &Resultado::Responde(vec![0x12, 0x34])
    );
    assert_eq!(achar(&linhas, 0x7A00), &Resultado::NaoExiste);
    // O texto do resumo traz o nome do OBDb.
    let r = resumo(&linhas);
    assert!(r.contains("22 005C = 7B"), "{r}");
    assert!(r.contains("OBDb"), "{r}");

    // Só leitura: os pedidos ao carro são de leitura e passam no filtro do
    // programa; os cabeçalhos são só os de diagnóstico conhecidos.
    for c in enviados.lock().unwrap().iter() {
        assert!(!c.starts_with("ATFCS"), "controle de fluxo manual: {c}");
        if !c.starts_with("AT") {
            assert!(
                ["01", "09", "22"].iter().any(|p| c.starts_with(p)),
                "pedido que não é de leitura: {c}"
            );
            assert!(check_terminal_command(c).is_ok(), "{c}");
        }
        if let Some(h) = c.strip_prefix("ATSH") {
            assert!(["7DF", "DB33F1", "DA11F1", "DA18F1"].contains(&h), "{c}");
        }
    }
}

#[test]
fn cambio_e_recusas() {
    let (sim, _) = OnixSimulado::novo();
    let mut elm = conectar(sim);
    let (_, cambio) = varrer_tudo(&mut elm, Central::Cambio, (0x1940, 0x1940));
    assert_eq!(achar(&cambio, 0x1940), &Resultado::Responde(vec![0x70]));
    let (_, motor) = varrer_tudo(&mut elm, Central::Motor, (0x2222, 0x2222));
    assert_eq!(achar(&motor, 0x2222), &Resultado::Condicao(0x22));
    // "Aguarde" que não termina: anotado, mas perguntado de novo depois.
    let (_, motor) = varrer_tudo(&mut elm, Central::Motor, (0x7878, 0x7878));
    assert_eq!(achar(&motor, 0x7878), &Resultado::Condicao(0x78));
    assert!(!achar(&motor, 0x7878).definitivo());
}

#[test]
fn silencio_nao_para_quando_o_carro_ainda_responde() {
    let (sim, _) = OnixSimulado::novo();
    let mut elm = conectar(sim);
    let dids = [0x4444, 0x4444, 0x4444, 0x005C];
    let mut linhas = Vec::new();
    let fim = varrer(
        &mut elm,
        &mut Perguntador::novo(true),
        Central::Motor,
        &dids,
        &AtomicBool::new(false),
        |l| {
            linhas.push(l.clone());
            Ok(())
        },
        |_, _| {},
    )
    .unwrap();
    assert_eq!(fim, Fim::Terminou);
    assert_eq!(linhas.len(), 4);
    assert_eq!(linhas[0].resultado, Resultado::Silencio);
}

#[test]
fn para_sozinha_se_o_carro_deixa_de_responder() {
    let (sim, _) = OnixSimulado::novo();
    let mut elm = conectar(sim.desligando_apos(5));
    let dids: Vec<u16> = (0x0100..0x0200).collect();
    let mut n = 0;
    let fim = varrer(
        &mut elm,
        &mut Perguntador::novo(true),
        Central::Motor,
        &dids,
        &AtomicBool::new(false),
        |_| {
            n += 1;
            Ok(())
        },
        |_, _| {},
    )
    .unwrap();
    assert_eq!(fim, Fim::CarroNaoResponde);
    assert!(
        n < 12,
        "deveria parar logo depois dos silêncios, parou em {n}"
    );
}

#[test]
fn pedido_de_parada_e_respeitado() {
    let (sim, _) = OnixSimulado::novo();
    let mut elm = conectar(sim);
    let fim = varrer(
        &mut elm,
        &mut Perguntador::novo(true),
        Central::Motor,
        &[0x005C],
        &AtomicBool::new(true),
        |_| Ok(()),
        |_, _| {},
    )
    .unwrap();
    assert_eq!(fim, Fim::Parada);
}

#[test]
fn gravacao_traz_padrao_e_montadora() {
    let (sim, _) = OnixSimulado::novo();
    let mut elm = conectar(sim);
    let linhas = rodada(
        &mut elm,
        &mut Perguntador::novo(true),
        &[0x0C, 0x05],
        &[(Central::Motor, 0x005C), (Central::Motor, 0x0001)],
        Instant::now(),
    );
    assert!(linhas.iter().any(|l| l.contains(";pid;")), "{linhas:?}");
    assert!(
        linhas.iter().any(|l| l.ends_with(";DA11;005C;7B")),
        "{linhas:?}"
    );
    assert!(
        linhas.iter().any(|l| l.ends_with(";DA11;0001;-nao_existe")),
        "{linhas:?}"
    );
}

#[test]
fn caminho_rapido_usa_o_digito_e_volta_ao_normal_se_recusado() {
    let (sim, enviados) = OnixSimulado::novo();
    let mut elm = conectar(sim);
    let mut p = Perguntador::novo(true);
    for did in [0x005C, 0x1154, 0x0001] {
        p.perguntar(&mut elm, Central::Motor, did);
    }
    assert_eq!(
        p.perguntar(&mut elm, Central::Motor, 0x0042),
        Resultado::Responde(vec![0x31, 0x2A])
    );
    assert!(p.rapido);
    let env = enviados.lock().unwrap().clone();
    assert!(env.contains(&"2211541".to_string()), "{env:?}");
    // O endereço é ajustado uma vez só.
    assert_eq!(
        env.iter().filter(|c| c.starts_with("ATSH")).count(),
        1,
        "{env:?}"
    );

    let (sim, _) = OnixSimulado::novo();
    let mut elm = conectar(sim.recusando_digito());
    let mut p = Perguntador::novo(true);
    p.perguntar(&mut elm, Central::Motor, 0x0001);
    assert_eq!(
        p.perguntar(&mut elm, Central::Motor, 0x005C),
        Resultado::Responde(vec![0x7B])
    );
    assert!(!p.rapido, "deveria ter voltado ao caminho normal");
}

#[test]
fn acha_as_centrais_que_existem_sem_guardar_os_bytes() {
    let (sim, enviados) = OnixSimulado::novo();
    let mut elm = conectar(sim);
    let achadas = procurar_centrais(&mut elm, &AtomicBool::new(false), |_| {});
    let enderecos: Vec<u8> = achadas.iter().map(|(u, _)| *u).collect();
    // Carroceria (DA40) responde ao F186; motor e câmbio recusam (0x31).
    assert_eq!(enderecos, [0x11, 0x18, 0x40], "{achadas:?}");
    assert_eq!(achadas[2].1, "responde");
    assert_eq!(achadas[0].1, "recusou_31");
    // Só pedidos de leitura (serviço 22) e comandos AT saíram.
    for cmd in enviados.lock().unwrap().iter() {
        assert!(check_terminal_command(cmd).is_ok(), "{cmd}");
    }
}

#[test]
fn varre_uma_central_nova_e_grava_com_o_endereco_dela() {
    let (sim, _) = OnixSimulado::novo();
    let mut elm = conectar(sim);
    let (fim, linhas) = varrer_tudo(&mut elm, Central::Outra(0x40), (0xF185, 0xF187));
    assert_eq!(fim, Fim::Terminou);
    assert_eq!(achar(&linhas, 0xF186), &Resultado::Responde(vec![0x01]));
    assert_eq!(achar(&linhas, 0xF185), &Resultado::NaoExiste);
    let texto = linhas
        .iter()
        .map(Linha::texto)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(texto.contains("DA40;F186;responde;01"), "{texto}");
    // Lida de volta, a linha volta como a mesma central.
    assert!(
        ler_varredura(&texto)
            .unwrap()
            .iter()
            .all(|l| l.central == Central::Outra(0x40))
    );
    assert_eq!(Central::de_sigla("DA11"), Some(Central::Motor));
    assert_eq!(Central::de_sigla("da18"), Some(Central::Cambio));
    assert_eq!(Central::de_sigla("40"), Some(Central::Outra(0x40)));
    assert_eq!(Central::de_sigla("DAF1"), None, "F1 é o testador");
    assert_eq!(Central::de_sigla("DA4"), None);
}
