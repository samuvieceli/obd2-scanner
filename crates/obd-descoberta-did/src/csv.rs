use obd_descoberta_did::{CABECALHO, Linha, ler_varredura};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

const VERSAO: &str = "# obd2-descoberta;v1;";

pub(super) struct Procedencia<'a> {
    pub origem: &'static str,
    pub ensaio: &'a str,
    pub ano: Option<u16>,
}

#[derive(Clone, Copy)]
pub(super) enum Tipo {
    Varredura,
    Centrais,
    Gravacao,
}

impl Tipo {
    fn finalidade(self) -> &'static str {
        match self {
            Self::Varredura => "varredura",
            Self::Centrais => "centrais",
            Self::Gravacao => "gravacao",
        }
    }

    fn colunas(self) -> &'static str {
        match self {
            Self::Varredura => CABECALHO,
            Self::Centrais => "endereco;resultado",
            Self::Gravacao => "ms;origem;chave;valor",
        }
    }
}

impl Procedencia<'_> {
    fn ano_texto(&self) -> String {
        self.ano.map_or("?".into(), |ano| ano.to_string())
    }

    pub fn cabecalho(&self, tipo: Tipo) -> String {
        format!(
            "{VERSAO}{};origem={};ensaio={};ano-modelo={}\n{}\n",
            tipo.finalidade(),
            self.origem,
            self.ensaio,
            self.ano_texto(),
            tipo.colunas(),
        )
    }

    fn validar(&self, texto: &str) -> Result<Vec<Linha>, String> {
        let sem_procedencia = "CSV antigo, vazio ou sem procedência reconhecida. Preserve-o e faça uma nova varredura em outro arquivo.";
        let (cabecalho, resto) = texto.split_once('\n').ok_or(sem_procedencia)?;
        let cabecalho = cabecalho
            .trim_end_matches('\r')
            .strip_prefix(VERSAO)
            .ok_or(sem_procedencia)?;
        let mut campos = cabecalho.split(';');
        if campos.next() != Some(Tipo::Varredura.finalidade()) {
            return Err("é necessário um CSV de varredura de DIDs. Confira --arquivo.".into());
        }
        if campos.next() != Some(&format!("origem={}", self.origem)) {
            return Err("a origem do CSV (real ou simulador) difere deste ensaio.".into());
        }
        if campos.next() != Some(&format!("ensaio={}", self.ensaio)) {
            return Err("o identificador do CSV difere de --ensaio.".into());
        }
        if campos.next() != Some(&format!("ano-modelo={}", self.ano_texto())) {
            return Err("o ano-modelo do CSV difere do ano informado nesta conexão.".into());
        }
        if campos.next().is_some() {
            return Err("a linha de procedência do CSV é inválida.".into());
        }
        let (colunas, linhas) = resto.split_once('\n').ok_or("faltam as colunas do CSV.")?;
        if colunas.trim_end_matches('\r') != Tipo::Varredura.colunas() {
            return Err("as colunas do CSV de varredura são inválidas.".into());
        }
        if !texto.ends_with('\n') {
            return Err("a última linha do CSV está incompleta. Preserve o arquivo.".into());
        }
        ler_varredura(linhas)
    }
}

pub(super) fn abrir_varredura(
    caminho: &Path,
    procedencia: &Procedencia<'_>,
) -> Result<(File, Vec<Linha>, bool), String> {
    let erro = |e| format!("não consegui abrir {}: {e}", caminho.display());
    let (mut arquivo, novo) = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(caminho)
    {
        Ok(arquivo) => (arquivo, true),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => (
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(caminho)
                .map_err(erro)?,
            false,
        ),
        Err(e) => return Err(erro(e)),
    };
    arquivo.try_lock().map_err(|e| {
        format!(
            "não consegui reservar {} para a varredura: {e}",
            caminho.display()
        )
    })?;
    if novo {
        arquivo
            .write_all(procedencia.cabecalho(Tipo::Varredura).as_bytes())
            .map_err(erro)?;
        Ok((arquivo, Vec::new(), true))
    } else {
        let linhas = ler_arquivo(&mut arquivo, caminho, procedencia)?;
        // A leitura deixou o cursor no fim, com a reserva ainda ativa.
        Ok((arquivo, linhas, false))
    }
}

pub(super) fn ler_para_gravacao(
    caminho: &Path,
    procedencia: &Procedencia<'_>,
) -> Result<Vec<Linha>, String> {
    let mut arquivo = File::open(caminho).map_err(|e| {
        format!(
            "não consegui abrir {}: {e}. Faça a varredura antes da gravação.",
            caminho.display()
        )
    })?;
    arquivo.try_lock_shared().map_err(|e| {
        format!(
            "não consegui reservar {} para leitura: {e}",
            caminho.display()
        )
    })?;
    ler_arquivo(&mut arquivo, caminho, procedencia)
}

fn ler_arquivo(
    arquivo: &mut File,
    caminho: &Path,
    procedencia: &Procedencia<'_>,
) -> Result<Vec<Linha>, String> {
    let mut texto = String::new();
    arquivo
        .read_to_string(&mut texto)
        .map_err(|e| format!("não consegui ler {}: {e}", caminho.display()))?;
    procedencia
        .validar(&texto)
        .map_err(|e| format!("{}: {e}", caminho.display()))
}
