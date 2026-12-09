//! Valida o teste das hipóteses do Onix (`--onix`) com o Onix simulado.

use std::sync::atomic::Ordering;
use std::time::Duration;

use obd_core::elm327::{Elm327, ElmConfig};
use obd_teste_velocidade::hipoteses::{self, Comparacao, Painel, comando_permitido};
use obd_teste_velocidade::sim_onix::{Enviados, OnixConexao, OpcoesOnix};

fn ligar(o: OpcoesOnix) -> (Elm327, Enviados) {
    let (s, chave, enviados) = OnixConexao::novo(o);
    let mut elm = Elm327::new(Box::new(s), ElmConfig::default());
    elm.initialize().expect("o simulador deve iniciar");
    chave.store(true, Ordering::Relaxed);
    enviados.lock().unwrap().clear();
    (elm, enviados)
}

fn rodar_todas(o: OpcoesOnix) -> (Vec<Comparacao>, Vec<String>, Vec<hipoteses::Sondagem>) {
    let (mut elm, enviados) = ligar(o);
    let painel = Painel::novo(hipoteses::PIDS_PAINEL, hipoteses::dids_padrao());
    let estr = hipoteses::estrategias();
    let sondagem = hipoteses::sondar(&mut elm, &painel.dids).expect("sondagem");
    let mut rodadas = Vec::new();
    for (i, p) in hipoteses::ordem(estr.len(), 1) {
        rodadas.push(
            hipoteses::rodar(&mut elm, &painel, &estr[i], p, Duration::from_millis(400))
                .expect("rodada"),
        );
    }
    let linhas = enviados.lock().unwrap().clone();
    (hipoteses::comparar(&estr, &rodadas), linhas, sondagem)
}

fn de<'a>(c: &'a [Comparacao], id: &str) -> &'a Comparacao {
    c.iter().find(|x| x.estrategia == id).expect(id)
}

#[test]
fn so_sai_leitura_e_enderecos_de_diagnostico() {
    let (_, linhas, _) = rodar_todas(OpcoesOnix::default());
    assert!(linhas.len() > 100);
    for l in &linhas {
        assert!(comando_permitido(l), "comando fora da lista: {l}");
    }
}

#[test]
fn no_onix_que_aceita_tudo_as_ideias_ganham_da_atual() {
    let (c, _, sondagem) = rodar_todas(OpcoesOnix::default());
    assert_eq!(sondagem.len(), 4);
    assert!(sondagem.iter().all(|s| s.positiva && s.centrais.len() == 1));
    let atual = de(&c, "atual");
    assert_eq!(atual.veredito, "base de comparação");
    assert!(atual.at_por_volta >= 3.5, "troca de endereço a cada volta");
    for id in ["motor", "geral_digito", "atual_digito22"] {
        let x = de(&c, id);
        assert!(x.veredito.starts_with("MELHOR"), "{id}: {}", x.veredito);
        assert!(x.pct_falha == 0.0);
    }
    assert!(de(&c, "geral").at_por_volta == 0.0);
    // A troca para o câmbio (1 vez por segundo) pesa mais em máquina lenta,
    // com poucas voltas em 400 ms: compara com a atual em vez de um número fixo.
    assert!(
        de(&c, "motor").at_por_volta < atual.at_por_volta / 2.0,
        "motor {} x atual {}",
        de(&c, "motor").at_por_volta,
        atual.at_por_volta
    );
    // Ler o turbo menos vezes nunca é recomendado; o câmbio lento pode.
    assert!(!de(&c, "turbo_devagar").veredito.starts_with("MELHOR"));
    assert!(!de(&c, "sp_turbo_devagar").veredito.starts_with("MELHOR"));
    assert!(!de(&c, "cambio_devagar").le_menos);
    assert!(!de(&c, "lentos_devagar").le_menos);
    assert!(
        de(&c, "motor_lentos_devagar")
            .veredito
            .starts_with("MELHOR")
    );
    assert!(!hipoteses::recomendacao(&c).contains("turbo_devagar"));
    assert!(de(&c, "so_modo01").le_menos);
    // Sem o perfil fica mais lento que com ele.
    assert!(de(&c, "sem_perfil").voltas_s < atual.voltas_s);
    assert!(de(&c, "sp_espera_curta").voltas_s > de(&c, "sem_perfil").voltas_s);
    let rec = hipoteses::recomendacao(&c);
    assert!(rec.starts_with("Recomendação"));
    assert!(!rec.lines().next().unwrap().contains("calculad"), "{rec}");
    // Turbo calculado: não pede o 20E3 e não conta como leitura faltando.
    let calc = de(&c, "turbo_calculado");
    assert!(calc.faltando.is_empty() && !calc.le_menos);
    assert!(calc.voltas_s > atual.voltas_s);
}

#[test]
fn geral_calado_e_agrupado_recusado_sao_apontados() {
    let (c, _, sondagem) = rodar_todas(OpcoesOnix {
        geral_responde_22: false,
        aceita_agrupado: false,
        ..Default::default()
    });
    assert!(
        sondagem
            .iter()
            .all(|s| s.centrais.is_empty() && !s.positiva)
    );
    for id in [
        "geral",
        "geral_digito",
        "sp_geral",
        "agrupado",
        "motor_agrupado",
    ] {
        let x = de(&c, id);
        assert!(x.veredito.starts_with("NÃO SERVE"), "{id}: {}", x.veredito);
    }
    assert!(de(&c, "motor").veredito.starts_with("MELHOR"));
}

#[test]
fn clone_que_recusa_troca_de_endereco_aparece_nas_falhas() {
    let (mut elm, _) = ligar(OpcoesOnix {
        at_falha_a_cada: Some(5),
        ..Default::default()
    });
    let painel = Painel::novo(hipoteses::PIDS_PAINEL, hipoteses::dids_padrao());
    let estr = hipoteses::estrategias();
    let r = hipoteses::rodar(&mut elm, &painel, &estr[0], 1, Duration::from_millis(400))
        .expect("rodada");
    assert!(r.at_falhos > 0);
    assert!(r.pct_falha > 0.0);
    // Depois de uma falha o endereço é mandado de novo e as leituras
    // continuam chegando.
    assert!(r.leituras_por_chave.contains_key("22328A"));
    assert!(r.at_por_volta < 8.0, "{}", r.at_por_volta);
}
