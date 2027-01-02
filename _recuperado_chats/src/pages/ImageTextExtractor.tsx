      <input
        type="file"
        ref={fileInputRef}
        onChange={handleFileInputChange}
        accept="image/*"
        className="hidden"
      />

      <PageHeader
        title={t('ocr.title', 'Extrator de Texto (OCR)')}
        subtitle={<>{t('ocr.subtitle', 'Extraia texto de imagens totalmente offline.')} <span className="dh-tag ml-1">tesseract</span></>}
        actions={
          <>
            <button onClick={handlePasteFromClipboard} className="dh-btn">
              <Clipboard size={16} className="text-zinc-400" />
              {t('ocr.pasteHint', 'Colar Screenshot (Ctrl+V)')}
            </button>
            <button onClick={handleSelectImage} className="dh-btn dh-btn-primary">
              <ImageIcon size={16} />
              {t('ocr.selectImage', 'Selecionar Imagem')}
            </button>
          </>
        }
      />

      {/* Options */}
      <div className="flex flex-wrap items-center gap-4 mb-4">
        <label className="flex items-center gap-2">
          <span className="dh-label">{t('ocr.language', 'Idioma')}</span>
          <select
            value={lang}
            onChange={(e) => setLang(e.target.value as any)}
            className="dh-input"
          >
            <option value="eng+por">{t('ocr.langPorEng', 'Português + Inglês')}</option>
            <option value="por">{t('ocr.langPor', 'Apenas Português')}</option>
            <option value="eng">{t('ocr.langEng', 'Apenas Inglês')}</option>
          </select>
        </label>

        <label className="flex items-center gap-2 text-[12.5px] text-zinc-300 cursor-pointer select-none">
          <input
            type="checkbox"
            checked={preprocess}
            onChange={(e) => setPreprocess(e.target.checked)}
          />
          <span>{t('ocr.preprocess', 'Filtro de contraste')}</span>
        </label>

        {imagePreview && (
          <button
            onClick={rerunOcr}
            disabled={isExtracting}
            className="dh-btn dh-btn-ghost dh-btn-sm ml-auto"
          >
            {isExtracting ? <Loader2 size={14} className="animate-spin" /> : <RefreshCw size={14} />}
            {t('ocr.extract', 'Re-extrair Texto')}
          </button>
        )}
      </div>

      {/* Main Workspace (Preview + Extracted Text) */}
      <div className="grid grid-cols-1 md:grid-cols-2 gap-4 h-[480px]">
        {/* Left: Image Dropzone / Preview */}
        <div
          onClick={!imagePreview ? handleSelectImage : undefined}
          className={`rounded-xl flex flex-col items-center justify-center p-4 relative overflow-hidden select-none transition-colors duration-150 ${
            imagePreview
              ? 'border border-zinc-800/80 bg-zinc-950'
              : isDragging
                ? 'border border-dashed border-blue-400 bg-blue-400/5 cursor-pointer'
                : 'border border-dashed border-zinc-800 hover:border-zinc-700 cursor-pointer'
          }`}
        >
          {imagePreview ? (
            <div className="w-full h-full flex flex-col items-center justify-center relative">
              <img
                src={imagePreview}
                alt="Preview"
                className="max-w-full max-h-full object-contain rounded-lg"
              />
              <button
                onClick={(e) => {
                  e.stopPropagation();
                  setImagePreview(null);
                  setImagePath(null);
                  setExtractedText('');
                }}
                className="dh-btn dh-btn-sm absolute top-2 right-2 bg-zinc-950/90"
                title={t('ocr.removeImage', 'Remover imagem')}
                aria-label={t('ocr.removeImage', 'Remover imagem')}
              >
                <X size={14} />
              </button>
            </div>
          ) : (
            <div className="text-center space-y-3 p-6">
              <UploadCloud size={20} className="mx-auto text-zinc-500" />
              <p className="text-[13px] text-zinc-300">{t('ocr.dragDrop', 'Arraste uma imagem ou clique para selecionar')}</p>
              <p className="dh-tag">{t('ocr.supportedFormats', 'jpg, png, webp, bmp ou Ctrl+V')}</p>
            </div>
          )}
        </div>

        {/* Right: Extracted Text Workspace */}
        <div className="border border-zinc-800/80 rounded-xl bg-zinc-950 flex flex-col overflow-hidden">
          <div className="h-11 px-3 border-b border-zinc-800/80 flex items-center justify-between">
            <h2 className="dh-section-title">{t('ocr.extractedTitle', 'Texto Reconhecido')}</h2>
            <button
              onClick={handleCopyText}
              disabled={!extractedText.trim()}
              className="dh-btn dh-btn-ghost dh-btn-sm"
            >
              {copied ? <Check size={14} className="text-emerald-400" /> : <Copy size={14} />}
              {copied ? t('ocr.textCopied', 'Copiado!') : t('ocr.copyText', 'Copiar')}
            </button>
          </div>

          <div className="flex-1 p-3 relative flex flex-col min-h-0">
            {isExtracting ? (
              <div className="flex-1 space-y-2.5" aria-busy="true" aria-label={t('ocr.processing', 'Processando reconhecimento óptico de caracteres...')}>
                {[92, 78, 85, 60, 88, 70, 45].map((w, i) => (
                  <div key={i} className="h-3 rounded bg-zinc-900 animate-pulse" style={{ width: `${w}%` }} />
                ))}
              </div>
            ) : (
              <>
                {isError && (
                  <div className="flex items-center justify-between gap-3 mb-2 text-[12px] text-red-400">
                    <span className="truncate">{extractedText}</span>
                    {imagePreview && (
                      <button onClick={rerunOcr} className="dh-btn dh-btn-sm shrink-0">
                        {t('common.retry', 'Tentar novamente')}
                      </button>
                    )}
                  </div>
                )}
                <textarea
                  value={extractedText}
                  onChange={(e) => setExtractedText(e.target.value)}
                  placeholder={t('ocr.placeholder', 'O texto extraído aparecerá aqui. Você poderá editar ou copiar livremente...')}
                  className="w-full h-full flex-1 bg-transparent text-[12.5px] text-zinc-200 resize-none font-mono focus:outline-none leading-relaxed placeholder:text-zinc-600"
                />
              </>
            )}
          </div>
        </div>
      </div>
    </div>
  );