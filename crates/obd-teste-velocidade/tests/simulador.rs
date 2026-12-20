//! Valida a ferramenta com o adaptador simulado, sem carro.

use std::sync::atomic::Ordering;
use std::time::Duration;

use obd_core::elm327::{Elm327, ElmConfig};
use obd_teste_velocidade::bateria::{self, Bateria};
use obd_teste_velocidade::sim::{AdaptadorSimulado, Cenario};
use obd_teste_velocidade::*;

fn ligar(cenario: Cenario) -> Elm327 {
    let (s, chave) = AdaptadorSimulado::novo(cenario);
    let mut elm = Elm327::new(Box::new(s), ElmConfig::default());
    elm.initialize().expect("o simulador deve iniciar");
    chave.store(true, Ordering::Relaxed);
    elm
}

fn medida(elm: &mut Elm327) -> Medida<'_> {
    Medida::novo(elm, PIDS_MODO01.to_vec())
}

fn rodar_rapido(cenario: Cenario) -> (Vec<Rodada>, Vec<Comparacao>) {
    let mut elm = ligar(cenario);
    let mut m = medida(&mut elm);
    let mut rodadas = Vec::new();
    for (nome, d) in plano(&[1, 2]) {
        let v = Variante {
            digito: d,
            ..Default::default()
        };
        rodadas.push(
            rodar(
                &mut m,
                &nome,
                "",
                &v,
                Duration::from_millis(500),
                &mut |_| {},
            )
            .expect("rodada"),
        );
    }
    let c = comparar(&rodadas);
    (rodadas, c)
}

#[test]
fn plano_alterna_a_b_a() {
    let nomes: Vec<_> = plano(&[1, 2]).into_iter().map(|p| p.0).collect();
    assert_eq!(nomes, ["A1", "B1", "A2", "B2", "A3"]);
}

#[test]
fn ganho_aparece_e_digito_1_perde_respostas() {
    let (rodadas, c) = rodar_rapido(Cenario::Ganha);
    assert!(rodadas.iter().all(|r| r.ok > 0 && r.timeouts == 0));
    assert_eq!(c.len(), 2);
    assert_eq!(c[0].veredito, Veredito::Ganhou, "{}", c[0].texto);
    assert!(c[0].texto.contains("menos respostas"));
    assert_eq!(c[1].veredito, Veredito::Ganhou, "{}", c[1].texto);
    assert!(!c[1].texto.contains("menos respostas"));
    let geral = veredito_geral(&c);
    assert!(
        geral.starts_with("GANHOU") && geral.contains("dígito 2"),
        "{geral}"
    );
}

#[test]
fn sem_espera_extra_nao_ha_diferenca() {
    let (_, c) = rodar_rapido(Cenario::Igual);
    assert!(
        c.iter().all(|c| c.veredito == Veredito::SemDiferenca),
        "{c:#?}"
    );
    assert!(veredito_geral(&c).starts_with("SEM DIFEREN"));
}

#[test]
fn adaptador_que_recusa_o_digito_da_erro() {
    let (rodadas, c) = rodar_rapido(Cenario::Recusa);
    assert!(rodadas[1].recusados > 0);
    assert!(
        c.iter().all(|c| c.veredito == Veredito::ErroNoAdaptador),
        "{c:#?}"
    );
    assert!(veredito_geral(&c).starts_with("ERRO NESTE ADAPTADOR"));
}

#[test]
fn rodada_traz_histograma_serie_e_registros() {
    let (rodadas, _) = rodar_rapido(Cenario::Ganha);
    let r = &rodadas[0];
    assert!(!r.histograma_ms.is_empty() && !r.mediana_por_segundo_ms.is_empty());
    assert_eq!(r.registros.len(), r.pedidos);
}

fn bateria_completa(cenario: Cenario) -> Bateria {
    let mut elm = ligar(cenario);
    let info = elm.info.clone();
    let mut m = medida(&mut elm);
    let dur = Duration::from_millis(500);
    let piso = bateria::medir_piso(m.elm, 10).unwrap();
    let respostas = bateria::medir_respostas(&mut m, 3).unwrap();
    let experimentos = bateria::experimentos()
        .iter()
        .map(|e| bateria::rodar_experimento(&mut m, e, dur, &mut |_| {}).unwrap())
        .collect();
    let var = Variante {
        digito: Some(1),
        ..Default::default()
    };
    let estab = bateria::rodar_estabilidade(&mut m, 0.5, &var, &mut |_| {}).unwrap();
    let mut b = Bateria {
        ferramenta: "t".into(),
        versao: "0".into(),
        inicio_unix: 0,
        duracao_total_s: 1.0,
        sistema: "teste".into(),
        simulado: true,
        conexao: bateria::Conexao {
            porta: "simulador".into(),
            velocidade: 0,
            detectada_automaticamente: false,
        },
        adaptador: bateria::AdaptadorInfo {
            versao: info.version,
            protocolo: info.protocol,
            clone_provavel: false,
            tensao_inicial: "12.4V".into(),
            tensao_final: "12.4V".into(),
            comandos_nao_aceitos: vec![],
            pids_suportados: vec![],
        },
        piso_link: Some(piso),
        respostas_por_pedido: respostas,
        experimentos,
        estabilidade: Some(estab),
        conclusoes: vec![],
        adaptador_restaurado: true,
    };
    b.conclusoes = bateria::conclusoes(&b);
    b
}

#[test]
fn bateria_completa_gera_relatorio_sem_chassi() {
    let b = bateria_completa(Cenario::Ganha);
    assert_eq!(b.experimentos.len(), 7);
    assert!(
        b.experimentos.iter().all(|e| e.comparacao.is_some()),
        "{:#?}",
        b.experimentos
            .iter()
            .map(|e| &e.observacao)
            .collect::<Vec<_>>()
    );
    // O dígito 1 com vários parâmetros acelera e a espera adaptativa agressiva também.
    let por_id = |id: &str| {
        b.experimentos
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .comparacao
            .clone()
            .unwrap()
    };
    assert_eq!(
        por_id("grupo").veredito,
        Veredito::Ganhou,
        "{}",
        por_id("grupo").texto
    );
    assert_eq!(por_id("adaptativo2").veredito, Veredito::Ganhou);
    // Grupos curtos com o dígito 1 funcionam e não são marcados como erro.
    assert_ne!(
        por_id("um_quadro").veredito,
        Veredito::ErroNoAdaptador,
        "{}",
        por_id("um_quadro").texto
    );
    assert_eq!(por_id("espera_40").veredito, Veredito::SemDiferenca);
    let est = b.estabilidade.as_ref().unwrap();
    assert_eq!(est.falhas, 0);
    assert!(est.nota.starts_with("Conexão estável"), "{}", est.nota);
    let json = serde_json::to_string(&b).unwrap();
    assert!(!json.contains(obd_core::simulator::DEMO_VIN));
    let txt = bateria::texto(&b);
    assert!(txt.contains("CONCLUSÕES") && txt.contains("Piso do rádio"));
    let csv = bateria::csv(&b);
    assert!(
        csv.starts_with("rodada,descricao,t_s,pedido,resultado,ms,respostas")
            && csv.lines().count() > 100
    );
}

#[test]
fn adaptador_que_recusa_o_digito_marca_erro_na_bateria() {
    let b = bateria_completa(Cenario::Recusa);
    let e = b.experimentos.iter().find(|e| e.id == "grupo").unwrap();
    assert_eq!(
        e.comparacao.as_ref().unwrap().veredito,
        Veredito::ErroNoAdaptador
    );
}

#[test]
fn comando_nao_aceito_pula_o_teste() {
    // O adaptador simulado aceita tudo; aqui só confere que preparar() recusa
    // comandos fora da lista permitida, sem mandá-los.
    let mut elm = ligar(Cenario::Ganha);
    let mut m = medida(&mut elm);
    let ruim = Variante {
        at: vec!["ATPP 0C SV 19".into()],
        ..Default::default()
    };
    assert!(bateria::preparar(&mut m, &ruim).is_err());
}
