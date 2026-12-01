//! Valida a ferramenta com o adaptador simulado, sem carro.

use std::sync::atomic::Ordering;
use std::time::Duration;

use obd_core::elm327::{Elm327, ElmConfig};
use obd_teste_velocidade::sim::{AdaptadorSimulado, Cenario};
use obd_teste_velocidade::*;

fn rodar_tudo(cenario: Cenario) -> (Vec<Rodada>, Vec<Comparacao>) {
    let (s, chave) = AdaptadorSimulado::novo(cenario);
    let mut elm = Elm327::new(Box::new(s), ElmConfig::default());
    elm.initialize().expect("o simulador deve iniciar");
    chave.store(true, Ordering::Relaxed);
    let pedidos = PEDIDOS.iter().map(|(c, n)| (c.to_string(), *n)).collect();
    let mut m = Medida {
        elm: &mut elm,
        pedidos,
    };
    let mut rodadas = Vec::new();
    for (nome, d) in plano(&[1, 2]) {
        rodadas.push(
            rodar(&mut m, &nome, d, Duration::from_millis(900), &mut |_| {}).expect("rodada"),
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
fn ganho_aparece_e_dígito_1_perde_respostas() {
    let (rodadas, c) = rodar_tudo(Cenario::Ganha);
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
    let (_, c) = rodar_tudo(Cenario::Igual);
    assert!(
        c.iter().all(|c| c.veredito == Veredito::SemDiferenca),
        "{c:#?}"
    );
    assert!(veredito_geral(&c).starts_with("SEM DIFEREN"));
}

#[test]
fn adaptador_que_recusa_o_digito_da_erro() {
    let (rodadas, c) = rodar_tudo(Cenario::Recusa);
    assert!(rodadas[1].recusados > 0);
    assert!(
        c.iter().all(|c| c.veredito == Veredito::ErroNoAdaptador),
        "{c:#?}"
    );
    assert!(veredito_geral(&c).starts_with("ERRO NESTE ADAPTADOR"));
}

#[test]
fn relatorio_nao_tem_chassi() {
    let (rodadas, comparacoes) = rodar_tudo(Cenario::Ganha);
    let r = Relatorio {
        ferramenta: "t".into(),
        versao: "0".into(),
        conexao: "simulador".into(),
        adaptador: "ELM327".into(),
        protocolo: "CAN".into(),
        pedidos_usados: vec![],
        duracao_por_rodada_s: 1.0,
        veredito_geral: veredito_geral(&comparacoes),
        rodadas,
        comparacoes,
        adaptador_restaurado: true,
        simulado: true,
    };
    let json = serde_json::to_string(&r).unwrap();
    assert!(!json.contains(obd_core::simulator::DEMO_VIN));
    assert!(texto(&r).contains("VEREDITO"));
}
