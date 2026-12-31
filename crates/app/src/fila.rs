//! Controle de fila FIFO (um trabalho por vez) e limite de taxa por usuario/servidor.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

const JANELA_LIMITE: Duration = Duration::from_secs(3600);

/// Limitador de taxa por janela deslizante de 1 hora (Secao 6).
#[derive(Debug)]
pub struct LimitadorTaxa {
    max_usuario_hora: usize,
    max_servidor_hora: usize,
    por_usuario: HashMap<u64, VecDeque<Instant>>,
    por_servidor: HashMap<u64, VecDeque<Instant>>,
}

impl LimitadorTaxa {
    pub fn new(max_usuario_hora: usize, max_servidor_hora: usize) -> Self {
        Self {
            max_usuario_hora,
            max_servidor_hora,
            por_usuario: HashMap::new(),
            por_servidor: HashMap::new(),
        }
    }

    /// Verifica e registra um pedido se estiver dentro dos limites.
    pub fn tentar_registrar(
        &mut self,
        user_id: u64,
        guild_id: Option<u64>,
        agora: Instant,
    ) -> Result<(), String> {
        let limite_usuario = self.max_usuario_hora;
        let fila_usuario = self.por_usuario.entry(user_id).or_default();
        podar(fila_usuario, agora);
        if limite_usuario > 0 && fila_usuario.len() >= limite_usuario {
            return Err(format!(
                "Você atingiu o limite de {limite_usuario} otimização(ões) por hora. Tente novamente mais tarde."
            ));
        }

        if let Some(gid) = guild_id {
            let limite_serv = self.max_servidor_hora;
            let fila_serv = self.por_servidor.entry(gid).or_default();
            podar(fila_serv, agora);
            if limite_serv > 0 && fila_serv.len() >= limite_serv {
                return Err(format!(
                    "Este servidor atingiu o limite de {limite_serv} otimização(ões) por hora. Tente novamente mais tarde."
                ));
            }
            fila_serv.push_back(agora);
        }

        // Re-obtem apos checagem do servidor para registrar somente se ambos permitirem
        self.por_usuario
            .entry(user_id)
            .or_default()
            .push_back(agora);
        Ok(())
    }

    /// Limpa entradas expiradas para manter consumo de memoria minimo.
    pub fn limpar_expirados(&mut self, agora: Instant) {
        self.por_usuario.retain(|_, q| {
            podar(q, agora);
            !q.is_empty()
        });
        self.por_servidor.retain(|_, q| {
            podar(q, agora);
            !q.is_empty()
        });
    }
}

fn podar(fila: &mut VecDeque<Instant>, agora: Instant) {
    while let Some(&t) = fila.front() {
        if agora.duration_since(t) >= JANELA_LIMITE {
            fila.pop_front();
        } else {
            break;
        }
    }
}

/// Rastreador de posicao na fila (1 = proximo/atual, 2 = 1 a frente, etc.).
#[derive(Debug, Default)]
pub struct ContadorFila {
    em_espera_ou_execucao: usize,
}

impl ContadorFila {
    pub fn enfileirar(&mut self) -> usize {
        self.em_espera_ou_execucao += 1;
        self.em_espera_ou_execucao
    }

    pub fn concluir(&mut self) {
        self.em_espera_ou_execucao = self.em_espera_ou_execucao.saturating_sub(1);
    }

    pub fn tamanho(&self) -> usize {
        self.em_espera_ou_execucao
    }
}
