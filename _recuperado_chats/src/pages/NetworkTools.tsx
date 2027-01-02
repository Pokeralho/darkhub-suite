import React, { useState } from 'react';
import { Activity, Server, ShieldCheck, Zap, Play, Search, Network, RefreshCw, Wifi, Info, Route } from 'lucide-react';

const NetworkTools = () => {
  const [activeTab, setActiveTab] = useState<'ping' | 'ports' | 'speed' | 'diag'>('ping');

  // Ping State
  const [pingHost, setPingHost] = useState('8.8.8.8');
  const [pingLog, setPingLog] = useState<string>('');
  const [pinging, setPinging] = useState(false);
  const [mtu, setMtu] = useState(1500);

  // Port Scan State
  const [portHost, setPortHost] = useState('127.0.0.1');
  const [portList, setPortList] = useState('80, 443, 8080, 3306, 21, 22');
  const [portResults, setPortResults] = useState<any[]>([]);
  const [scanning, setScanning] = useState(false);

  // SpeedTest State
  const [speedState, setSpeedState] = useState<'idle' | 'ping' | 'down' | 'up' | 'done'>('idle');
  const [speedMetrics, setSpeedMetrics] = useState({ ping: 0, down: 0, up: 0 });

  // Diagnostics State
  const [diagLog, setDiagLog] = useState('');
  const [diagBusy, setDiagBusy] = useState('');
  const [tracertHost, setTracertHost] = useState('8.8.8.8');

  const runPing = async () => {
    if (!pingHost) return;
    setPinging(true);
    setPingLog(`Iniciando Ping para ${pingHost}...\n`);
    try {
      const res = await window.darkhub?.network?.ping?.(pingHost);
      if (res?.ok) {
        setPingLog(prev => prev + res.output + `\nLatência Média: ${res.latency}ms\n`);
        if (res.latency > 0) {
          setMtu(res.latency < 50 ? 1500 : 1492);
        }
      } else {
        setPingLog(prev => prev + `Erro: ${res?.error || res?.output || 'Desconhecido'}\n`);
      }
    } catch (e: any) {
      setPingLog(prev => prev + `Exceção: ${e.message}\n`);
    } finally {
      setPinging(false);
    }
  };

  const runPortScan = async () => {
    if (!portHost || !portList) return;
    setScanning(true);
    setPortResults([]);
    try {
      const ports = portList.split(',').map(p => parseInt(p.trim())).filter(p => !isNaN(p));
      const res = await window.darkhub?.network?.portScan?.({ host: portHost, ports });
      if (res?.ok) setPortResults(res.results);
    } catch (e) {
      console.error(e);
    } finally {
      setScanning(false);
    }
  };

  const runSpeedTest = async () => {
    setSpeedState('ping');
    setSpeedMetrics({ ping: 0, down: 0, up: 0 });
    try {
      const pingStart = Date.now();
      await fetch('https://speed.cloudflare.com/__down?bytes=0');
      setSpeedMetrics(m => ({ ...m, ping: Date.now() - pingStart }));
      setSpeedState('down');

      const dlStart = Date.now();
      const dlRes = await fetch('https://speed.cloudflare.com/__down?bytes=50000000', { cache: 'no-store' });
      const blob = await dlRes.blob();
      const dlMbps = ((blob.size * 8) / 1000000) / ((Date.now() - dlStart) / 1000);
      setSpeedMetrics(m => ({ ...m, down: Math.round(dlMbps) }));
      setSpeedState('up');

      const upData = new Uint8Array(20000000);
      const upStart = Date.now();
      await fetch('https://speed.cloudflare.com/__up', { method: 'POST', body: upData });
      const upMbps = ((upData.byteLength * 8) / 1000000) / ((Date.now() - upStart) / 1000);
      setSpeedMetrics(m => ({ ...m, up: Math.round(upMbps) }));
      setSpeedState('done');
    } catch (e) {
      console.error(e);
      setSpeedState('done');
    }
  };

  const runDiag = async (label: string, fn: () => Promise<any>) => {
    setDiagBusy(label);
    setDiagLog(`>>> ${label}\n`);
    try {
      const res = await fn();
      setDiagLog(`>>> ${label}\n\n${res?.output || 'Sem saída.'}\n`);
    } catch (e: any) {
      setDiagLog(`>>> ${label}\n\nErro: ${e.message}\n`);
    } finally {