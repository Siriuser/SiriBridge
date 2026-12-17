//! Public TLS is opt-in and uses the same limited phone routes as the companion.
//! A socket permit covers handshake, headers, request body and model response.
use crate::{Service, phone};
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use std::{sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{Semaphore, watch},
    task::{JoinHandle, JoinSet},
    time::{sleep, timeout},
};
use tokio_rustls::TlsAcceptor;

pub struct Listener {
    tx: watch::Sender<TlsAcceptor>,
    task: JoinHandle<()>,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Listener {
    pub fn running(&self) -> bool {
        !self.task.is_finished()
    }
    pub fn reload(&self, tls: TlsAcceptor) {
        self.tx.send_replace(tls);
    }
    pub fn start(socket: TcpListener, h: Service, tls: TlsAcceptor, host: String) -> Self {
        let (tx, rx) = watch::channel(tls);
        let task = tokio::spawn(async move {
            let permits = Arc::new(Semaphore::new(48));
            let app = phone::public_routes(h);
            let mut workers = JoinSet::new();
            loop {
                tokio::select! {
                    Some(_) = workers.join_next(), if !workers.is_empty()=>{},
                    result=socket.accept()=>{
                        let Ok((stream,_))=result else{sleep(Duration::from_millis(250)).await;continue};
                        let Ok(permit)=permits.clone().try_acquire_owned() else {continue};
                        let tls=rx.borrow().clone();
                        let service=TowerToHyperService::new(app.clone());
                        let expected=host.clone();
                        workers.spawn(async move{
                            let _permit=permit;
                            let Ok(Ok(tls))=timeout(Duration::from_secs(7),tls.accept(stream)).await else{return};
                            if tls.get_ref().1.server_name()!=Some(expected.as_str()){return;}
                            let mut http=http1::Builder::new();
                            http.timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(10))
                                .max_headers(64).max_buf_size(32768).keep_alive(false);
                            let _=timeout(Duration::from_secs(135),http.serve_connection(TokioIo::new(tls),service)).await;
                        });
                    }
                }
            }
        });
        Self { tx, task }
    }
}
