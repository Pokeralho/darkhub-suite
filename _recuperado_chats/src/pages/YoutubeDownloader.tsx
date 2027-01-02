                    return (
                      <button
                        key={o.id}
                        role="radio"
                        aria-checked={active}
                        onClick={() => setPreset(o.id)}
                        className={`px-3 py-2 rounded-lg border text-left transition-colors ${
                          active ? 'border-blue-400/70 bg-zinc-800/60 text-zinc-50' : 'border-zinc-800 text-zinc-300 hover:border-zinc-700 hover:text-zinc-100'
                        }`}
                      >
                        <div className="flex items-center gap-1.5 text-xs font-medium">
                          <span className={active ? 'text-blue-300' : 'text-zinc-500'}>{o.icon}</span>
                          {o.label}
                        </div>
                        <span className="text-[11px] text-zinc-500 block mt-0.5">{o.desc}</span>
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-5 text-[12.5px] text-zinc-300">
                <label className="flex items-center gap-2 cursor-pointer select-none">
                  <input type="checkbox" checked={embedThumbnail} onChange={(e) => setEmbedThumbnail(e.target.checked)} />
                  <ImageIcon size={14} className="text-zinc-500" />
                  <span>{t('youtube.embedThumbnail', 'Embutir Capa (Cover Art)')}</span>
                </label>
                <label className="flex items-center gap-2 cursor-pointer select-none">
                  <input type="checkbox" checked={embedMetadata} onChange={(e) => setEmbedMetadata(e.target.checked)} />
                  <Tag size={14} className="text-zinc-500" />
                  <span>{t('youtube.embedMetadata', 'Embutir Tags ID3 (Artista/Álbum)')}</span>
                </label>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-3 pt-4 border-t border-zinc-800/80">
                <div className="flex items-center gap-2 min-w-0">
                  {!info.isPlaylist && videoFormats.length > 0 && (
                    <select
                      value={preset === 'custom' ? customFormatId : ''}
                      onChange={(e) => {
                        if (e.target.value) {
                          setPreset('custom');
                          setCustomFormatId(e.target.value);
                        }
                      }}
                      className="dh-input max-w-xs truncate font-mono text-xs"
                    >
                      <option value="">{t('youtube.customFormatOption', 'Ou formato customizado...')}</option>
                      {videoFormats.map((f: any) => (
                        <option key={f.id} value={f.id}>
                          {f.ext?.toUpperCase()} • {f.resolution || 'Video'} {f.fps ? `(${f.fps}fps)` : ''} {f.formatNote ? `[${f.formatNote}]` : ''} - ID:{f.id}
                        </option>
                      ))}
                    </select>
                  )}
                </div>

                <button
                  onClick={handleDownload}
                  disabled={isDownloading || (preset === 'custom' && !customFormatId)}