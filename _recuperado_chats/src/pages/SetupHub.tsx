                                  aria-checked={isSelected}
                                  disabled={installing}
                                  onClick={() => toggleApp(app.id)}
                                  className={`w-full text-left flex items-start gap-2.5 px-2 py-1.5 -mx-2 rounded-md transition-colors ${isSelected ? 'bg-blue-500/[0.07]' : 'hover:bg-zinc-900'} disabled:opacity-50 disabled:cursor-not-allowed`}
                                >
                                  <span className="mt-0.5 shrink-0">
                                    {isSelected ? <CheckSquare size={16} className="text-blue-300" /> : <Square size={16} className="text-zinc-600" />}
                                  </span>
                                  <span className="min-w-0 flex-1">
                                    <span className={`block text-[13px] ${isSelected ? 'text-zinc-50 font-medium' : 'text-zinc-200'}`}>{app.name}</span>
                                    {app.desc ? <span className="block text-[12px] text-zinc-500 truncate">{t(`app.desc.${app.id}`, app.desc)}</span> : null}
                                  </span>
                                </button>
                              </li>