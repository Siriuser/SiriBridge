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
use tokio_rustls::{
    LazyConfigAcceptor,
    rustls::{self, ServerConfig},
};

pub const PROTOCOL: &[u8] = b"acme-tls/1";
pub type Tls = Arc<ServerConfig>;
#[derive(Clone, Default)]
pub struct Keys {
    normal: Option<Tls>,
    challenge: Option<Tls>,
}

#[derive(Clone)]
pub struct Control(watch::Sender<Keys>);
impl Control {
    pub fn challenge(&self, config: Option<Tls>) {
        self.0.send_modify(|keys| keys.challenge = config);
    }
    pub fn normal(&self, config: Option<Tls>) {
        self.0.send_modify(|keys| keys.normal = config);
    }
}

pub struct Listener {
    pub control: Control,
    task: JoinHandle<()>,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Listener {
    pub fn running(&self) -> bool {
        !self.task.is_finished() && self.control.0.borrow().normal.is_some()
    }
    pub fn start(socket: TcpListener, h: Service, host: String) -> Self {
        let (tx, rx) = watch::channel(Keys::default());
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
                        let keys=rx.borrow().clone();
                        let service=TowerToHyperService::new(app.clone());
                        let expected=host.clone();
                        workers.spawn(async move{
                            let _permit=permit;
                            let handshake=async{
                                let hello=LazyConfigAcceptor::new(rustls::server::Acceptor::default(),stream).await.ok()?;
                                if hello.client_hello().server_name()!=Some(expected.as_str()){return None;}
                                let acme=hello.client_hello().alpn().is_some_and(|list| list.eq([PROTOCOL]));
                                let config=if acme {keys.challenge?}else{keys.normal?};
                                let tls=hello.into_stream(config).await.ok()?;
                                // ACME validation ends at the handshake; it cannot reach HTTP.
                                if acme {return None;}
                                Some(tls)
                            };
                            let Ok(Some(tls))=timeout(Duration::from_secs(7),handshake).await else{return};
                            let mut http=http1::Builder::new();
                            http.timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(10))
                                .max_headers(64).max_buf_size(32768).keep_alive(false);
                            let _=timeout(Duration::from_secs(135),http.serve_connection(TokioIo::new(tls),service)).await;
                        });
                    }
                }
            }
        });
        Self {
            control: Control(tx),
            task,
        }
    }
}
