import React, { useEffect, useState } from 'react';
import { HelpTip } from '../components/HelpTip';

interface LicenseStatus {
  valid: boolean;
  tier?: string;
  expiresAt?: string;
  daysLeft?: number | null;
  reason?: string;
}

interface LicensePageProps {
  onActivated?: (status: LicenseStatus) => void;
}

const LICENSE_ERROR_MESSAGES: Record<string, string> = {
  invalid_key_format: 'Formato de chave invalido.',
  not_found: 'Chave nao encontrada.',
  expired: 'Esta chave expirou.',
  revoked: 'Esta chave foi revogada.',
  activation_limit: 'Limite de dispositivos atingido para esta chave.',
  hardware_mismatch: 'Esta chave ja esta vinculada a outro dispositivo.',
  license_server_unavailable: 'Nao foi possivel concluir a ativacao agora. Verifique a internet e tente novamente.',
  license_service_not_configured: 'Servico de licencas nao configurado nesta instalação.'
}

function friendlyLicenseError(error?: string) {
  if (!error) return 'Chave invalida.'
  return LICENSE_ERROR_MESSAGES[error] || 'Nao foi possivel ativar esta chave.'
}

export const LicensePage: React.FC<LicensePageProps> = ({ onActivated }) => {
  const [licenseKey, setLicenseKey] = useState('');
  const [status, setStatus] = useState<LicenseStatus | null>(null);
  const [loading, setLoading] = useState(false);
  const [message, setMessage] = useState('');

  const darkhub = window.darkhub;

  const loadStatus = async () => {
    try {
      const result = await darkhub?.license?.getStatus();
      setStatus(result);
    } catch (err) {
      console.error(err);
    }
  };

  useEffect(() => {
    loadStatus();
  }, []);

  const handleActivate = async () => {
    if (!licenseKey.trim()) return;

    setLoading(true);
    setMessage('');

    try {
      const result = await darkhub?.license?.activate(licenseKey.trim().toUpperCase());

      if (result?.ok) {
        setMessage(`Licenca ativada com sucesso. Tier: ${result.tier}`);
        const nextStatus = await darkhub?.license?.getStatus?.({ fast: true });
        if (nextStatus?.valid) {
          setStatus(nextStatus);
          onActivated?.(nextStatus);
        } else {
          await loadStatus();
        }
        setLicenseKey('');
      } else {
        setMessage(friendlyLicenseError(result?.error));
      }
    } catch (err: any) {
      setMessage(`Erro ao ativar: ${err.message}`);
    } finally {
      setLoading(false);
    }
  };

  const handleDeactivate = async () => {
    if (!confirm('Tem certeza que deseja desativar a licenca?')) return;

    try {
      await darkhub?.license?.deactivate();
      setMessage('Licenca desativada.');
      await loadStatus();
    } catch (err: any) {
      setMessage(`Erro: ${err.message}`);
    }
  };

  return (
    <div className="p-8 max-w-3xl mx-auto">
      <div className="flex items-center gap-2 mb-2">
        <h1 className="text-3xl font-bold text-white">Licenca DarkHub</h1>
        <HelpTip
          title="Licenca DarkHub"
          description="Ativa sua chave DarkHub e salva o acesso neste dispositivo quando a resposta e valida."