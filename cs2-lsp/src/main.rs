mod analysis;
mod db;
mod pos;

use pos::LineIndex;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tower_lsp_server::jsonrpc::Result;
use tower_lsp_server::ls_types::*;
use tower_lsp_server::{Client, LanguageServer, LspService, Server};

struct Backend {
    client: Client,
    /// Open documents by URI. Full sync: cfg files are small, so every change re-sends and re-parses the file.
    docs: Mutex<HashMap<String, String>>,
    utf8: AtomicBool,
    /// `--cheat-protected`: report commands that need `sv_cheats 1`. Off by default; practice cfgs use them on purpose.
    cheat_protected: bool,
}

impl Backend {
    fn text(&self, uri: &Uri) -> Option<String> {
        self.docs.lock().unwrap().get(uri.as_str()).cloned()
    }

    async fn update(&self, uri: Uri, text: String, version: i32) {
        let mut diags = analysis::diagnostics(&text, &self.index(&text));
        if !self.cheat_protected {
            diags.retain(|d| {
                d.code != Some(NumberOrString::String(analysis::CHEAT_PROTECTED.into()))
            });
        }
        self.docs
            .lock()
            .unwrap()
            .insert(uri.as_str().to_owned(), text);
        self.client
            .publish_diagnostics(uri, diags, Some(version))
            .await;
    }

    fn index<'a>(&self, text: &'a str) -> LineIndex<'a> {
        LineIndex::new(text, self.utf8.load(Ordering::Relaxed))
    }
}

impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        let utf8 = params
            .capabilities
            .general
            .and_then(|g| g.position_encodings)
            .is_some_and(|e| e.contains(&PositionEncodingKind::UTF8));
        self.utf8.store(utf8, Ordering::Relaxed);
        Ok(InitializeResult {
            server_info: Some(ServerInfo {
                name: "cs2-lsp".into(),
                version: Some(env!("CARGO_PKG_VERSION").into()),
            }),
            capabilities: ServerCapabilities {
                position_encoding: Some(if utf8 {
                    PositionEncodingKind::UTF8
                } else {
                    PositionEncodingKind::UTF16
                }),
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                semantic_tokens_provider: Some(
                    SemanticTokensOptions {
                        legend: analysis::legend(),
                        full: Some(SemanticTokensFullOptions::Bool(true)),
                        ..Default::default()
                    }
                    .into(),
                ),
                completion_provider: Some(CompletionOptions {
                    resolve_provider: Some(true),
                    trigger_characters: Some(vec![" ".into(), "\"".into(), ";".into()]),
                    ..Default::default()
                }),
                ..Default::default()
            },
            ..Default::default()
        })
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, p: DidOpenTextDocumentParams) {
        self.update(
            p.text_document.uri,
            p.text_document.text,
            p.text_document.version,
        )
        .await;
    }

    async fn did_change(&self, mut p: DidChangeTextDocumentParams) {
        // Full sync: the last change holds the whole document.
        if let Some(change) = p.content_changes.pop() {
            self.update(p.text_document.uri, change.text, p.text_document.version)
                .await;
        }
    }

    async fn did_close(&self, p: DidCloseTextDocumentParams) {
        self.docs
            .lock()
            .unwrap()
            .remove(p.text_document.uri.as_str());
        self.client
            .publish_diagnostics(p.text_document.uri, Vec::new(), None)
            .await;
    }

    async fn hover(&self, p: HoverParams) -> Result<Option<Hover>> {
        let pos = p.text_document_position_params;
        let Some(text) = self.text(&pos.text_document.uri) else {
            return Ok(None);
        };
        let idx = self.index(&text);
        Ok(analysis::hover(&text, &idx, idx.byte(pos.position)))
    }

    async fn completion(&self, p: CompletionParams) -> Result<Option<CompletionResponse>> {
        let pos = p.text_document_position;
        let Some(text) = self.text(&pos.text_document.uri) else {
            return Ok(None);
        };
        let idx = self.index(&text);
        Ok(Some(CompletionResponse::Array(analysis::completion(
            &text,
            &idx,
            idx.byte(pos.position),
        ))))
    }

    async fn semantic_tokens_full(
        &self,
        p: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        let Some(text) = self.text(&p.text_document.uri) else {
            return Ok(None);
        };
        let data = analysis::semantic_tokens(&text, &self.index(&text));
        Ok(Some(
            SemanticTokens {
                result_id: None,
                data,
            }
            .into(),
        ))
    }

    async fn completion_resolve(&self, item: CompletionItem) -> Result<CompletionItem> {
        Ok(analysis::resolve(item))
    }
}

#[tokio::main]
async fn main() {
    let cheat_protected = std::env::args().any(|a| a == "--cheat-protected");
    let (service, socket) = LspService::new(|client| Backend {
        client,
        docs: Mutex::default(),
        utf8: AtomicBool::new(false),
        cheat_protected,
    });
    Server::new(tokio::io::stdin(), tokio::io::stdout(), socket)
        .serve(service)
        .await;
}
