# --- lines from 238 ---
    if (r) r(v);
  };

  useEffect(() => {
    if (showConsole && logBottomRef.current) {
      logBottomRef.current.scrollIntoView({ behavior: 'smooth' });
    }
  }, [logs, showConsole]);
# --- lines from 829 ---
  const loadHagsStatus = async () => {
    if (!api()?.getHagsStatus) return;
    setHagsStatus((prev) => ({ ...prev, loading: true }));
    try {
      const res = await api().getHagsStatus();
      if (res?.ok) {
        const state = res.state ?? (res.enabled ? 'on' : res.value === '1' ? 'off' : 'default');
        setHagsStatus({ loading: false, state });
      } else {
        setHagsStatus({ loading: false, state: 'unknown', error: res?.error });
      }
    } catch (e: any) {
      setHagsStatus({ loading: false, state: 'unknown', error: e?.message || String(e) });
    }