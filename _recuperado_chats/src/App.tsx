    <div className="space-y-2">
      <div className="h-5 w-48 rounded bg-zinc-900" />
      <div className="h-3 w-80 max-w-full rounded bg-zinc-900/70" />
    </div>
    <div className="grid grid-cols-1 lg:grid-cols-3 gap-3">
      <div className="h-28 rounded-lg bg-zinc-900/70 lg:col-span-2" />
      <div className="h-28 rounded-lg bg-zinc-900/70" />
    </div>
    <div className="h-40 rounded-lg bg-zinc-900/50" />
  </div>
);

const App = () => {
  const [currentPage, setCurrentPage] = useState(pageFromHash);
  const lastReportRef = useRef<number>(0)
  const currentPageRef = useRef<string>(currentPage)
  currentPageRef.current = currentPage

  useEffect(() => {
    if (window.location.hash.replace(/^#/, '') !== currentPage) window.history.replaceState(null, '', `#${currentPage}`);
  }, [currentPage]);

  // screenshot shutter sound, wherever the user is (the window may be in the tray)
  useEffect(() => window.darkhub?.share?.onEvent?.((m: any) => { if (m?.type === 'screenshot' && m.sound) void import('./lib/shutterSound').then((x) => x.playShutter()); }), []);

  useEffect(() => {
    const onHash = () => { const p = pageFromHash(); setCurrentPage((cur) => (cur === p ? cur : p)); };
    window.addEventListener('hashchange', onHash);
    return () => window.removeEventListener('hashchange', onHash);
  }, []);

  useEffect(() => {
    const report = async (payload: any) => {
      const now = Date.now()
      if (now - lastReportRef.current < 3000) return
      lastReportRef.current = now
      try {
        const res = await window.darkhub?.discord?.reportError?.({
          source: 'renderer',
          page: currentPageRef.current,
          ...payload
        })
        if (res && res.ok === false) {
          console.warn('Discord error report failed:', res.error)
        }
      } catch {}
    }

    const onError = (event: any) => {
      const message = event?.message ?? 'Unknown error'
      const stack = event?.error?.stack ?? ''
      report({ message, stack })
    }

    const onRejection = (event: any) => {
      const reason = event?.reason
      const message = reason?.message ?? String(reason ?? 'Unhandled rejection')
      const stack = reason?.stack ?? ''
      report({ message, stack })
    }