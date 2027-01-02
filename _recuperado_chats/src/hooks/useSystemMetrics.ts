import { useState, useEffect } from 'react';

/**
 * Assina o stream de telemetria de hardware (hardware:update).
 *
 * O polling no processo main (WMI/PowerShell/nvidia-smi) só roda enquanto
 * houver pelo menos um consumidor ativo: ao montar, este hook avisa o main
 * via hardware:startPolling; ao desmontar (ex: usuário navega para outra
 * página), avisa hardware:stopPolling. Isso evita consumo de CPU/I-O
 * contínuo quando o Dashboard/SystemMonitor não estão visíveis.
 */
export const useSystemMetrics = () => {
  const [metrics, setMetrics] = useState<any>(null);

  useEffect(() => {
    let unsubscribe: (() => void) | undefined;

    window.darkhub?.hardware?.startPolling?.().catch(() => {});

    if (window.darkhub?.hardware?.onUpdate) {
      // O main process agora envia apenas os sensores que mudaram desde a
      // última emissão (diff raso), então fazemos merge em vez de substituir
      // o objeto inteiro — preserva sensores que não vieram nesse tick.
      unsubscribe = window.darkhub.hardware.onUpdate((data: any) => {
        setMetrics((prev: any) => (prev ? { ...prev, ...data } : data));
      });
    }

    return () => {
      if (unsubscribe) {
        unsubscribe();
      }
      window.darkhub?.hardware?.stopPolling?.().catch(() => {});
    };
  }, []);

  return metrics;
};
