use super::*;
use obd_core::simulator::DEMO_VIN;
use std::fs;

struct PastaTemporaria(PathBuf);

impl Drop for PastaTemporaria {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn valida_procedencia_antes_de_reutilizar_o_csv_e_restaura_o_adaptador() {
    let raiz = PastaTemporaria(std::env::temp_dir().join(format!(
        "obd2-descoberta-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    )));
    fs::create_dir(&raiz.0).unwrap();
    let mut o = Opcoes {
        ensaio: "sintetico-01".into(),
        listar: false,
        gravar: false,
        listar_centrais: false,
        candidatas_so: false,
        centrais: vec![Central::Motor],
        centrais_dadas: true,
        faixa: (0x7A00, 0x7A00),
        arquivo: "descoberta-onix.csv".into(),
        rapido: true,
        porta: None,
        baud: None,
        saida: raiz.0.clone(),
        simulador: true,
        pausa: false,
    };
    let (_tx, teclas) = mpsc::channel();
    let executar = |o: &Opcoes| {
        let (sim, enviados) = OnixSimulado::novo();
        let mut elm = Elm327::new(Box::new(sim), ElmConfig::default());
        elm.initialize().unwrap();
        let resultado = rodar_conectado(o, &teclas, elm);
        let comandos = enviados.lock().unwrap().clone();
        assert_eq!(comandos[comandos.len() - 2..], ["ATD", "ATZ"]);
        (resultado, comandos)
    };

    executar(&o).0.unwrap();
    let pasta = raiz.0.join("simulador/ensaio-sintetico-01");
    let csv = pasta.join(&o.arquivo);
    let anterior = fs::read_to_string(&csv).unwrap();
    let ano = anterior.lines().next().unwrap().rsplit_once('=').unwrap().1;
    assert_ne!(ano, "?");
    o.faixa = (0x7A00, 0x7A01);
    o.centrais.push(Central::Outra(0x40));
    let (resultado, comandos) = executar(&o);
    resultado.unwrap();
    assert_eq!(
        comandos.iter().filter(|c| c.starts_with("227A00")).count(),
        1
    );
    let completo = fs::read_to_string(&csv).unwrap();
    assert!(completo.starts_with(&anterior));
    assert!(completo.contains("DA11;7A01;responde;1234"));
    assert!(completo.contains("DA40;7A00;nao_existe;"));
    assert!(!completo.contains(DEMO_VIN));

    o.gravar = true;
    executar(&o).0.unwrap();
    o.gravar = false;
    o.listar_centrais = true;
    executar(&o).0.unwrap();
    o.listar_centrais = false;
    let saida = |prefixo: &str| {
        let arquivo = fs::read_dir(&pasta)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with(prefixo)
            })
            .unwrap();
        fs::read_to_string(arquivo).unwrap()
    };
    let gravacao = saida("gravacao-");
    assert!(gravacao.contains(";DA11;7A01;1234"));
    let centrais = saida("centrais-");
    assert!(centrais.contains("DA11;recusou_31"));
    let arquivos_antes = fs::read_dir(&pasta).unwrap().count();
    for (conteudo, motivo) in [
        (centrais, "CSV de varredura"),
        (gravacao, "CSV de varredura"),
        (completo.replace("origem=simulador", "origem=real"), "origem"),
        (completo.replace("ensaio=sintetico-01", "ensaio=sintetico-02"), "--ensaio"),
        (completo.replace(&format!("ano-modelo={ano}"), "ano-modelo=?"), "ano-modelo"),
        (format!("{completo}DA11;DEAD;responde;X\n"), "inválida"),
        (completo.trim_end().to_owned(), "incompleta"),
        ("# obd2-descoberta, ano-modelo 2022\ncentral;did;resultado;dados\nDA11;005C;responde;7B\n".into(), "sem procedência"),
    ] {
        fs::write(&csv, &conteudo).unwrap();
        for gravar in [false, true] {
            o.gravar = gravar;
            let (resultado, comandos) = executar(&o);
            let erro = resultado.unwrap_err();
            assert!(erro.contains(motivo), "{erro}");
            assert!(!comandos.iter().any(|c| c.starts_with("22")), "{comandos:?}");
            assert_eq!(fs::read_to_string(&csv).unwrap(), conteudo);
            assert_eq!(fs::read_dir(&pasta).unwrap().count(), arquivos_antes);
        }
    }
}

#[test]
fn b2_dedup_remove_duplicatas_nao_adjacentes_preservando_ordem() {
    let entrada = vec![
        "P0300".into(),
        "P0420".into(),
        "P0300".into(),
        "P0171".into(),
        "P0420".into(),
    ];
    assert_eq!(
        dedup_preservando_ordem(entrada),
        vec!["P0300", "P0420", "P0171"]
    );
    assert!(dedup_preservando_ordem(Vec::new()).is_empty());
}

#[test]
fn silencio_nao_e_uma_lista_vazia() {
    use obd_core::elm327::DtcQuality;
    let vazio = Leitura {
        codes: vec![],
        quality: DtcQuality::Complete,
    };
    let ausente = Leitura {
        codes: vec![],
        quality: DtcQuality::Unavailable,
    };
    assert!(comparar(Some(&vazio), Some(&vazio)).starts_with("Nenhum"));
    for (a, d) in [(&vazio, &ausente), (&ausente, &vazio), (&ausente, &ausente)] {
        assert!(comparar(Some(a), Some(d)).starts_with("Sem duas"));
    }
}
