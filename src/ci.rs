//! Frozen MIDI-CI management values and the shared caller-driven session.
use crate::files::{bytes, frozen, limit, uint};
use crate::messages::{integer, Message};
use middy::messages::PrimitiveMessage;
use middy::{ci as model, ci as session};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyTuple};

#[doc = ci_doc!(Address)]
#[pyclass(frozen, module = "middy.ci")]
#[derive(Clone)]
struct Address {
    value: model::Address,
}
#[pymethods]
impl Address {
    #[staticmethod]
    #[pyo3(signature=(*,channel))]
    #[doc = ci_doc!(Address.channel)]
    fn channel(channel: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(Self {
            value: model::Address::channel(int(channel)?).map_err(error)?,
        })
    }
    #[classattr]
    const GROUP: Self = Self {
        value: model::Address::GROUP,
    };
    #[classattr]
    const FUNCTION_BLOCK: Self = Self {
        value: model::Address::FUNCTION_BLOCK,
    };
    #[getter]
    #[doc = ci_doc!(Address.channel_number)]
    fn channel_number(&self) -> Option<u8> {
        self.value.channel_number()
    }
    fn __repr__(&self) -> String {
        match self.value.channel_number() {
            Some(n) => format!("Address.channel(channel={n})"),
            None if self.value == model::Address::GROUP => "Address.GROUP".into(),
            None => "Address.FUNCTION_BLOCK".into(),
        }
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| v.value == self.value)
    }
    fn __hash__(&self) -> u64 {
        crate::tuning::hash(&self.value)
    }
}
#[doc = ci_doc!(Header)]
#[pyclass(frozen, module = "middy.ci")]
#[derive(Clone)]
struct Header {
    value: model::Header,
}
frozen!(Header;source_muid,destination_muid,version,address;{
    #[new]#[pyo3(signature=(*,source_muid,destination_muid,version=2,address=None))]
    fn new(source_muid:&Bound<'_,PyAny>,destination_muid:&Bound<'_,PyAny>,#[pyo3(from_py_with=int)]version:i64,address:Option<PyRef<'_,Address>>)->PyResult<Self>{Ok(Self{value:model::Header::new(int(source_muid)?,int(destination_muid)?,version,address.map_or(model::Address::FUNCTION_BLOCK,|v|v.value)).map_err(error)?})}
    #[getter]#[doc = ci_doc!(Header.source_muid)] fn source_muid(&self)->u32{self.value.source_muid()}
    #[getter]#[doc = ci_doc!(Header.destination_muid)] fn destination_muid(&self)->u32{self.value.destination_muid()}
    #[getter]#[doc = ci_doc!(Header.version)] fn version(&self)->u8{self.value.version()}
    #[getter]#[doc = ci_doc!(Header.address)] fn address(&self)->Address{Address{value:self.value.address()}}
});
#[doc = ci_doc!(Identity)]
#[pyclass(frozen, module = "middy.ci")]
#[derive(Clone)]
struct Identity {
    value: model::Identity,
}
frozen!(Identity;manufacturer,family,model,revision;{
    #[new]#[pyo3(signature=(*,manufacturer,family,model,revision))]
    fn new(manufacturer:&Bound<'_,PyAny>,family:&Bound<'_,PyAny>,model:&Bound<'_,PyAny>,revision:&Bound<'_,PyAny>)->PyResult<Self>{Ok(Self{value:model::Identity::new(bytes(manufacturer,3)?,int(family)?,int(model)?,bytes(revision,4)?).map_err(error)?})}
    #[getter]#[doc = ci_doc!(Identity.manufacturer)] fn manufacturer<'py>(&self,py:Python<'py>)->Bound<'py,PyBytes>{PyBytes::new(py,self.value.manufacturer())}
    #[getter]#[doc = ci_doc!(Identity.family)] fn family(&self)->u16{self.value.family()}
    #[getter]#[doc = ci_doc!(Identity.model)] fn model(&self)->u16{self.value.model()}
    #[getter]#[doc = ci_doc!(Identity.revision)] fn revision<'py>(&self,py:Python<'py>)->Bound<'py,PyBytes>{PyBytes::new(py,self.value.revision())}
});
#[doc = ci_doc!(DiscoveryInfo)]
#[pyclass(frozen, module = "middy.ci")]
#[derive(Clone)]
struct DiscoveryInfo {
    value: model::DiscoveryInfo,
}
frozen!(DiscoveryInfo;identity,capabilities,max_sysex,output_path;{
    #[new]#[pyo3(signature=(*,identity,capabilities,max_sysex,output_path=None))]
    fn new(identity:PyRef<'_,Identity>,capabilities:&Bound<'_,PyAny>,max_sysex:&Bound<'_,PyAny>,output_path:Option<&Bound<'_,PyAny>>)->PyResult<Self>{Ok(Self{value:model::DiscoveryInfo::new(identity.value.clone(),int(capabilities)?,int(&crate::units::normalize(max_sysex,"byte","integer")?)?,output_path.map(int).transpose()?).map_err(error)?})}
    #[getter]#[doc = ci_doc!(DiscoveryInfo.identity)] fn identity(&self)->Identity{Identity{value:self.value.identity().clone()}}
    #[getter]#[doc = ci_doc!(DiscoveryInfo.capabilities)] fn capabilities(&self)->u8{self.value.capabilities()}
    #[getter]#[doc = ci_doc!(DiscoveryInfo.max_sysex)] fn max_sysex(&self)->u32{self.value.max_sysex()}
    #[getter]#[doc = ci_doc!(DiscoveryInfo.output_path)] fn output_path(&self)->Option<u8>{self.value.output_path()}
});
#[doc = ci_doc!(Notice)]
#[pyclass(frozen, module = "middy.ci")]
#[derive(Clone)]
struct Notice {
    value: model::Notice,
}
frozen!(Notice;original,status,status_data,details,message_text;{
    #[new]#[pyo3(signature=(*,original,status,status_data,details,message_text))]
    fn new(original:&Bound<'_,PyAny>,status:&Bound<'_,PyAny>,status_data:&Bound<'_,PyAny>,details:&Bound<'_,PyAny>,message_text:&Bound<'_,PyAny>)->PyResult<Self>{Ok(Self{value:model::Notice::new(int(original)?,int(status)?,int(status_data)?,bytes(details,5)?,bytes(message_text,16383)?).map_err(error)?})}
    #[getter]#[doc = ci_doc!(Notice.original)] fn original(&self)->u8{self.value.original()}
    #[getter]#[doc = ci_doc!(Notice.status)] fn status(&self)->u8{self.value.status()}
    #[getter]#[doc = ci_doc!(Notice.status_data)] fn status_data(&self)->u8{self.value.status_data()}
    #[getter]#[doc = ci_doc!(Notice.details)] fn details<'py>(&self,py:Python<'py>)->Bound<'py,PyBytes>{PyBytes::new(py,self.value.details())}
    #[getter]#[doc = ci_doc!(Notice.message_text)] fn message_text<'py>(&self,py:Python<'py>)->Bound<'py,PyBytes>{PyBytes::new(py,self.value.message_text())}
});
macro_rules! management_class {
    ($name:ident; $($field:ident),*; {$($method:item)*})=>{
        #[doc = ci_doc!($name)]
        #[pyclass(frozen,extends=Message,module="middy.ci")]
        struct $name {value:model::Management}
        frozen!($name;header,$($field,)*extensions;{
            $($method)*
            #[getter]#[doc = ci_doc!($name.header)] fn header(&self)->Header{Header{value:self.value.header().clone()}}
            #[getter]#[doc = ci_doc!($name.extensions)] fn extensions<'py>(&self,py:Python<'py>)->Bound<'py,PyBytes>{PyBytes::new(py,self.value.extensions())}
        });
    }
}
management_class!(Discovery;info;{
    #[new]#[pyo3(signature=(*,header,info,extensions=None))]
    fn new(header:PyRef<'_,Header>,info:PyRef<'_,DiscoveryInfo>,extensions:Option<&Bound<'_,PyAny>>)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:build(&header,model::Body::Discovery(info.value.clone()),extensions)?}))}
    #[getter]#[doc = ci_doc!(Discovery.info)] fn info(&self)->DiscoveryInfo{let model::Body::Discovery(value)=self.value.body()else{unreachable!()};DiscoveryInfo{value:value.clone()}}
});
management_class!(DiscoveryReply;info,function_block;{
    #[new]#[pyo3(signature=(*,header,info,function_block=None,extensions=None))]
    fn new(header:PyRef<'_,Header>,info:PyRef<'_,DiscoveryInfo>,function_block:Option<&Bound<'_,PyAny>>,extensions:Option<&Bound<'_,PyAny>>)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:build(&header,model::Body::DiscoveryReply{info:info.value.clone(),function_block:optional_byte(function_block)?},extensions)?}))}
    #[getter]#[doc = ci_doc!(DiscoveryReply.info)] fn info(&self)->DiscoveryInfo{let model::Body::DiscoveryReply{info,..}=self.value.body()else{unreachable!()};DiscoveryInfo{value:info.clone()}}
    #[getter]#[doc = ci_doc!(DiscoveryReply.function_block)] fn function_block(&self)->Option<u8>{let model::Body::DiscoveryReply{function_block,..}=self.value.body()else{unreachable!()};*function_block}
});
management_class!(EndpointInquiry;;{
    #[new]#[pyo3(signature=(*,header,extensions=None))]
    fn new(header:PyRef<'_,Header>,extensions:Option<&Bound<'_,PyAny>>)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:build(&header,model::Body::EndpointInquiry,extensions)?}))}
});
management_class!(EndpointReply;product_instance_id;{
    #[new]#[pyo3(signature=(*,header,product_instance_id,extensions=None))]
    fn new(header:PyRef<'_,Header>,product_instance_id:String,extensions:Option<&Bound<'_,PyAny>>)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:build(&header,model::Body::EndpointReply{product_instance_id},extensions)?}))}
    #[getter]#[doc = ci_doc!(EndpointReply.product_instance_id)] fn product_instance_id(&self)->&str{let model::Body::EndpointReply{product_instance_id}=self.value.body()else{unreachable!()};product_instance_id}
});
management_class!(InvalidateMuid;target;{
    #[new]#[pyo3(signature=(*,header,target,extensions=None))]
    fn new(header:PyRef<'_,Header>,target:&Bound<'_,PyAny>,extensions:Option<&Bound<'_,PyAny>>)->PyResult<crate::messages::MessageInitializer<Self>>{let target=uint(target)?.try_into().map_err(|_|PyValueError::new_err("target exceeds u32"))?;Ok(crate::messages::MessageInitializer(Self{value:build(&header,model::Body::InvalidateMuid{target},extensions)?}))}
    #[getter]#[doc = ci_doc!(InvalidateMuid.target)] fn target(&self)->u32{let model::Body::InvalidateMuid{target}=self.value.body()else{unreachable!()};*target}
});
management_class!(Ack;notice;{
    #[new]#[pyo3(signature=(*,header,notice,extensions=None))]
    fn new(header:PyRef<'_,Header>,notice:PyRef<'_,Notice>,extensions:Option<&Bound<'_,PyAny>>)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:build(&header,model::Body::Ack(notice.value.clone()),extensions)?}))}
    #[getter]#[doc = ci_doc!(Ack.notice)] fn notice(&self)->Notice{let model::Body::Ack(value)=self.value.body()else{unreachable!()};Notice{value:value.clone()}}
});
management_class!(Nak;notice;{
    #[new]#[pyo3(signature=(*,header,notice=None,extensions=None))]
    fn new(header:PyRef<'_,Header>,notice:Option<PyRef<'_,Notice>>,extensions:Option<&Bound<'_,PyAny>>)->PyResult<crate::messages::MessageInitializer<Self>>{Ok(crate::messages::MessageInitializer(Self{value:build(&header,model::Body::Nak(notice.map(|v|v.value.clone())),extensions)?}))}
    #[getter]#[doc = ci_doc!(Nak.notice)] fn notice(&self)->Option<Notice>{let model::Body::Nak(value)=self.value.body()else{unreachable!()};value.clone().map(|value|Notice{value})}
});
#[doc = ci_doc!(Route)]
#[pyclass(frozen, module = "middy.ci")]
#[derive(Clone)]
struct Route {
    value: session::Route,
}
frozen!(Route;input,output,group;{
    #[new]#[pyo3(signature=(*,input,output,group=None))]
    fn new(input:String,output:String,group:Option<&Bound<'_,PyAny>>)->PyResult<Self>{Ok(Self{value:session::Route::new(input,output,group.map(int).transpose()?).map_err(error)?})}
    #[getter]#[doc = ci_doc!(Route.input)] fn input(&self)->&str{self.value.input()}
    #[getter]#[doc = ci_doc!(Route.output)] fn output(&self)->&str{self.value.output()}
    #[getter]#[doc = ci_doc!(Route.group)] fn group(&self)->Option<u8>{self.value.group()}
});
#[doc = ci_doc!(Peer)]
#[pyclass(frozen, module = "middy.ci")]
struct Peer {
    value: session::Peer,
}
#[pymethods]
impl Peer {
    #[getter]
    #[doc = ci_doc!(Peer.muid)]
    fn muid(&self) -> u32 {
        self.value.muid
    }
    #[getter]
    #[doc = ci_doc!(Peer.version)]
    fn version(&self) -> u8 {
        self.value.version
    }
    #[getter]
    #[doc = ci_doc!(Peer.info)]
    fn info(&self) -> DiscoveryInfo {
        DiscoveryInfo {
            value: self.value.info.clone(),
        }
    }
    #[getter]
    #[doc = ci_doc!(Peer.function_block)]
    fn function_block(&self) -> Option<u8> {
        self.value.function_block
    }
    #[getter]
    #[doc = ci_doc!(Peer.product_instance_id)]
    fn product_instance_id(&self) -> Option<&str> {
        self.value.product_instance_id.as_deref()
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| v.value == self.value)
    }
    fn __hash__(&self) -> u64 {
        crate::tuning::hash(&self.value)
    }
}
#[doc = ci_doc!(Action)]
#[pyclass(frozen, module = "middy.ci")]
struct Action {
    value: session::Action,
}
#[pymethods]
impl Action {
    #[getter]
    #[doc = ci_doc!(Action.token)]
    fn token(&self) -> u64 {
        self.value.token
    }
    #[getter]
    #[doc = ci_doc!(Action.route)]
    fn route(&self) -> Route {
        Route {
            value: self.value.route.clone(),
        }
    }
    #[getter]
    #[doc = ci_doc!(Action.message)]
    fn message(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        to_python(py, self.value.message.clone())
    }
    fn __repr__(&self) -> String {
        format!(
            "Action(token={}, output={:?}, group={:?}, kind={})",
            self.value.token,
            self.value.route.output(),
            self.value.route.group(),
            self.value.message.kind()
        )
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| v.value == self.value)
    }
    fn __hash__(&self) -> u64 {
        crate::tuning::hash(&self.value)
    }
}
#[doc = ci_doc!(Observation)]
#[pyclass(frozen, module = "middy.ci")]
struct Observation {
    value: session::Observation,
}
#[pymethods]
impl Observation {
    #[getter]
    #[doc = ci_doc!(Observation.kind)]
    fn kind(&self) -> &str {
        &self.value.kind
    }
    #[getter]
    #[doc = ci_doc!(Observation.peer_muid)]
    fn peer_muid(&self) -> Option<u32> {
        self.value.peer_muid
    }
    #[getter]
    #[doc = ci_doc!(Observation.token)]
    fn token(&self) -> Option<u64> {
        self.value.token
    }
    #[getter]
    #[doc = ci_doc!(Observation.message)]
    fn message(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        self.value
            .message
            .clone()
            .map(|v| to_python(py, v))
            .transpose()
    }
    #[getter]
    #[doc = ci_doc!(Observation.reason)]
    fn reason(&self) -> &str {
        &self.value.reason
    }
    fn __repr__(&self) -> String {
        format!(
            "Observation(kind={:?}, peer_muid={:?}, token={:?}, reason={:?})",
            self.value.kind, self.value.peer_muid, self.value.token, self.value.reason
        )
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        other
            .extract::<PyRef<'_, Self>>()
            .is_ok_and(|v| v.value == self.value)
    }
    fn __hash__(&self) -> u64 {
        crate::tuning::hash(&self.value)
    }
}
#[doc = ci_doc!(Session)]
#[pyclass(module = "middy.ci")]
struct Session {
    value: session::Session,
}
#[pymethods]
impl Session {
    #[new]
    #[pyo3(signature=(*,local_muid,identity,route,output_path=0,function_block=None,max_sysex=1_048_576,peer_limit=16,exchange_limit=16,reply_byte_limit=8_388_608))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        local_muid: &Bound<'_, PyAny>,
        identity: PyRef<'_, Identity>,
        route: PyRef<'_, Route>,
        #[pyo3(from_py_with=int)] output_path: i64,
        function_block: Option<&Bound<'_, PyAny>>,
        #[pyo3(from_py_with=byte_count)] max_sysex: i64,
        #[pyo3(from_py_with=limit)] peer_limit: usize,
        #[pyo3(from_py_with=limit)] exchange_limit: usize,
        #[pyo3(from_py_with=crate::units::bytes)] reply_byte_limit: usize,
    ) -> PyResult<Self> {
        Ok(Self {
            value: session::Session::new(
                int(local_muid)?,
                identity.value.clone(),
                route.value.clone(),
                output_path,
                function_block.map(int).transpose()?,
                max_sysex,
                peer_limit,
                exchange_limit,
                reply_byte_limit,
            )
            .map_err(error)?,
        })
    }
    #[getter]
    #[doc = ci_doc!(Session.local_muid)]
    fn local_muid(&self) -> u32 {
        self.value.local_muid()
    }
    #[getter]
    #[doc = ci_doc!(Session.active)]
    fn active(&self) -> bool {
        self.value.active()
    }
    #[getter]
    #[doc = ci_doc!(Session.route)]
    fn route(&self) -> Route {
        Route {
            value: self.value.route().clone(),
        }
    }
    #[getter]
    #[doc = ci_doc!(Session.peers)]
    fn peers(&self) -> Vec<Peer> {
        self.value
            .peers()
            .iter()
            .cloned()
            .map(|value| Peer { value })
            .collect()
    }
    #[getter]
    #[doc = ci_doc!(Session.pending_count)]
    fn pending_count(&self) -> usize {
        self.value.pending_count()
    }
    #[pyo3(signature=(*,now_ns,timeout=3_000_000_000), text_signature="($self, *, now_ns, timeout=3.0)")]
    #[doc = ci_doc!(Session.discover)]
    fn discover(
        &mut self,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
        #[pyo3(from_py_with=crate::units::duration)] timeout: u64,
    ) -> PyResult<Action> {
        Ok(Action {
            value: self.value.discover(now_ns, timeout).map_err(error)?,
        })
    }
    #[pyo3(signature=(*,peer_muid,now_ns,timeout))]
    #[doc = ci_doc!(Session.inquire_endpoint)]
    fn inquire_endpoint(
        &mut self,
        peer_muid: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
        #[pyo3(from_py_with=crate::units::duration)] timeout: u64,
    ) -> PyResult<Action> {
        let peer = uint(peer_muid)?
            .try_into()
            .map_err(|_| PyValueError::new_err("peer_muid exceeds u32"))?;
        Ok(Action {
            value: self
                .value
                .inquire_endpoint(peer, now_ns, timeout)
                .map_err(error)?,
        })
    }
    #[pyo3(signature=(*,token,sent,now_ns))]
    #[doc = ci_doc!(Session.report_send)]
    fn report_send(
        &mut self,
        py: Python<'_>,
        #[pyo3(from_py_with=uint)] token: u64,
        #[pyo3(from_py_with=crate::ump::boolean)] sent: bool,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<Vec<Py<PyAny>>> {
        updates(
            py,
            self.value.report_send(token, sent, now_ns).map_err(error)?,
        )
    }
    #[pyo3(signature=(message,*,input,group=None,now_ns))]
    #[doc = ci_doc!(Session.feed)]
    fn feed(
        &mut self,
        py: Python<'_>,
        message: &Bound<'_, PyAny>,
        input: &str,
        group: Option<&Bound<'_, PyAny>>,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<Vec<Py<PyAny>>> {
        let group = optional_byte(group)?;
        let result = if let Ok(v) = message.extract::<PyRef<'_, crate::messages::SysEx>>() {
            self.value.feed(&v.value, input, group, now_ns)
        } else {
            self.value
                .feed(&extract(message)?.sysex(), input, group, now_ns)
        };
        updates(py, result.map_err(error)?)
    }
    #[pyo3(signature=(*,now_ns))]
    #[doc = ci_doc!(Session.poll)]
    fn poll(
        &mut self,
        py: Python<'_>,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<Vec<Py<PyAny>>> {
        updates(py, self.value.poll(now_ns).map_err(error)?)
    }
    #[pyo3(signature=(*,reason))]
    #[doc = ci_doc!(Session.reset)]
    fn reset(&mut self, py: Python<'_>, reason: String) -> PyResult<Vec<Py<PyAny>>> {
        updates(py, self.value.reset(reason))
    }
    #[pyo3(signature=(*,local_muid,now_ns))]
    #[doc = ci_doc!(Session.restart)]
    fn restart(
        &mut self,
        local_muid: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<()> {
        self.value.restart(int(local_muid)?, now_ns).map_err(error)
    }
    #[pyo3(signature=(message,*,now_ns,timeout))]
    #[doc = ci_doc!(Session.respond)]
    fn respond(
        &mut self,
        message: &Bound<'_, PyAny>,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
        #[pyo3(from_py_with=crate::units::duration)] timeout: u64,
    ) -> PyResult<Action> {
        Ok(Action {
            value: self
                .value
                .respond(extract(message)?, now_ns, timeout)
                .map_err(error)?,
        })
    }
}
#[pyfunction]
#[doc = ci_doc!(decode)]
fn decode(
    py: Python<'_>,
    message: PyRef<'_, crate::messages::SysEx>,
) -> PyResult<Option<Py<PyAny>>> {
    model::decode(&message.value)
        .map_err(error)?
        .map(|v| to_python(py, v))
        .transpose()
}
pub fn encode_message(message: &Bound<'_, PyAny>) -> Option<Vec<u8>> {
    extract(message)
        .ok()
        .map(|v| v.encode().expect("validated system message"))
}
fn extract(message: &Bound<'_, PyAny>) -> PyResult<model::Management> {
    macro_rules! cases{($($name:ident),*)=>{$(if let Ok(v)=message.extract::<PyRef<'_,$name>>(){return Ok(v.value.clone());})*};}
    cases!(
        Discovery,
        DiscoveryReply,
        EndpointInquiry,
        EndpointReply,
        InvalidateMuid,
        Ack,
        Nak
    );
    Err(PyTypeError::new_err(
        "expected a supported MIDI-CI management message",
    ))
}
pub(crate) fn to_python(py: Python<'_>, value: model::Management) -> PyResult<Py<PyAny>> {
    macro_rules! object {
        ($name:ident) => {
            Ok(Py::new(
                py,
                PyClassInitializer::from(Message::default()).add_subclass($name { value }),
            )?
            .into_any())
        };
    }
    match value.body() {
        model::Body::Discovery(_) => object!(Discovery),
        model::Body::DiscoveryReply { .. } => object!(DiscoveryReply),
        model::Body::EndpointInquiry => object!(EndpointInquiry),
        model::Body::EndpointReply { .. } => object!(EndpointReply),
        model::Body::InvalidateMuid { .. } => object!(InvalidateMuid),
        model::Body::Ack(_) => object!(Ack),
        model::Body::Nak(_) => object!(Nak),
    }
}

pub(crate) fn construct(
    object: &Bound<'_, PyAny>,
    fields: &Bound<'_, PyDict>,
    metadata: &Option<std::sync::Arc<crate::messages::Metadata>>,
) -> PyResult<Option<Py<PyAny>>> {
    use crate::messages::{field, optional_field};
    crate::messages::construct_message!(object, metadata;
        Discovery => Discovery::new(field(fields,"header")?.extract::<PyRef<'_, Header>>().map_err(|e|crate::messages::argument_error(fields.py(),"header",e.into()))?, field(fields,"info")?.extract::<PyRef<'_, DiscoveryInfo>>().map_err(|e|crate::messages::argument_error(fields.py(),"info",e.into()))?, optional_field(fields,"extensions")?.as_ref()),
        DiscoveryReply => DiscoveryReply::new(field(fields,"header")?.extract::<PyRef<'_, Header>>().map_err(|e|crate::messages::argument_error(fields.py(),"header",e.into()))?, field(fields,"info")?.extract::<PyRef<'_, DiscoveryInfo>>().map_err(|e|crate::messages::argument_error(fields.py(),"info",e.into()))?, optional_field(fields,"function_block")?.as_ref(), optional_field(fields,"extensions")?.as_ref()),
        EndpointInquiry => EndpointInquiry::new(field(fields,"header")?.extract::<PyRef<'_, Header>>().map_err(|e|crate::messages::argument_error(fields.py(),"header",e.into()))?, optional_field(fields,"extensions")?.as_ref()),
        EndpointReply => EndpointReply::new(field(fields,"header")?.extract::<PyRef<'_, Header>>().map_err(|e|crate::messages::argument_error(fields.py(),"header",e.into()))?, crate::messages::converted_field(fields,"product_instance_id",|v|v.extract::<String>())?, optional_field(fields,"extensions")?.as_ref()),
        InvalidateMuid => InvalidateMuid::new(field(fields,"header")?.extract::<PyRef<'_, Header>>().map_err(|e|crate::messages::argument_error(fields.py(),"header",e.into()))?, &field(fields,"target")?, optional_field(fields,"extensions")?.as_ref()),
        Ack => Ack::new(field(fields,"header")?.extract::<PyRef<'_, Header>>().map_err(|e|crate::messages::argument_error(fields.py(),"header",e.into()))?, field(fields,"notice")?.extract::<PyRef<'_, Notice>>().map_err(|e|crate::messages::argument_error(fields.py(),"notice",e.into()))?, optional_field(fields,"extensions")?.as_ref()),
        Nak => Nak::new(field(fields,"header")?.extract::<PyRef<'_, Header>>().map_err(|e|crate::messages::argument_error(fields.py(),"header",e.into()))?, field(fields,"notice")?.extract::<Option<PyRef<'_, Notice>>>().map_err(|e|crate::messages::argument_error(fields.py(),"notice",e.into()))?, optional_field(fields,"extensions")?.as_ref()));
    Ok(None)
}
fn updates(py: Python<'_>, values: Vec<session::Update>) -> PyResult<Vec<Py<PyAny>>> {
    values
        .into_iter()
        .map(|v| match v {
            session::Update::Send(value) => Ok(Py::new(py, Action { value })?.into_any()),
            session::Update::Observe(value) => Ok(Py::new(py, Observation { value })?.into_any()),
        })
        .collect()
}
fn build(
    header: &Header,
    body: model::Body,
    extensions: Option<&Bound<'_, PyAny>>,
) -> PyResult<model::Management> {
    model::Management::new(
        header.value.clone(),
        body,
        extensions
            .map(|v| bytes(v, 1_048_576))
            .transpose()?
            .unwrap_or_default(),
    )
    .map_err(error)
}
fn optional_byte(value: Option<&Bound<'_, PyAny>>) -> PyResult<Option<u8>> {
    value
        .map(|v| {
            uint(v)?
                .try_into()
                .map_err(|_| PyValueError::new_err("value exceeds byte range"))
        })
        .transpose()
}
fn int(value: &Bound<'_, PyAny>) -> PyResult<i64> {
    integer(value, "value")
}
fn error(e: middy::messages::ValueError) -> PyErr {
    PyValueError::new_err(e.to_string())
}

#[doc = ci_doc!(Browser)]
#[pyclass(module = "middy.ci")]
pub(crate) struct Browser {
    pub(crate) value: middy::ci::Browser,
}
#[pymethods]
impl Browser {
    #[getter]
    #[doc = ci_doc!(Browser.route)]
    fn route(&self) -> Route {
        Route {
            value: self.value.route().clone(),
        }
    }
    #[new]
    #[pyo3(signature=(*,local_muid,identity,route,output_path=0,function_block=None,max_sysex=1_048_576,peer_limit=16,exchange_limit=16,reply_byte_limit=8_388_608,discovery_timeout=3_000_000_000,endpoint_timeout=1_000_000_000,timeout=30_000_000_000,detail_limit=128), text_signature="(*, local_muid, identity, route, output_path=0, function_block=None, max_sysex=1048576, peer_limit=16, exchange_limit=16, reply_byte_limit=8388608, discovery_timeout=3.0, endpoint_timeout=1.0, timeout=30.0, detail_limit=128)")]
    #[allow(clippy::too_many_arguments)]
    fn new(
        local_muid: &Bound<'_, PyAny>,
        identity: PyRef<'_, Identity>,
        route: PyRef<'_, Route>,
        #[pyo3(from_py_with=int)] output_path: i64,
        function_block: Option<&Bound<'_, PyAny>>,
        #[pyo3(from_py_with=byte_count)] max_sysex: i64,
        #[pyo3(from_py_with=limit)] peer_limit: usize,
        #[pyo3(from_py_with=limit)] exchange_limit: usize,
        #[pyo3(from_py_with=crate::units::bytes)] reply_byte_limit: usize,
        #[pyo3(from_py_with=crate::units::duration)] discovery_timeout: u64,
        #[pyo3(from_py_with=crate::units::duration)] endpoint_timeout: u64,
        #[pyo3(from_py_with=crate::units::duration)] timeout: u64,
        #[pyo3(from_py_with=limit)] detail_limit: usize,
    ) -> PyResult<Self> {
        let session = session::Session::new(
            int(local_muid)?,
            identity.value.clone(),
            route.value.clone(),
            output_path,
            function_block.map(int).transpose()?,
            max_sysex,
            peer_limit,
            exchange_limit,
            reply_byte_limit,
        )
        .map_err(error)?;
        Ok(Self {
            value: middy::ci::Browser::new(
                session,
                discovery_timeout,
                endpoint_timeout,
                timeout,
                detail_limit,
            )
            .map_err(error)?,
        })
    }

    #[doc = ci_doc!(Browser.start)]
    fn start(
        &mut self,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<Vec<Action>> {
        Ok(self
            .value
            .start(now_ns)
            .map_err(error)?
            .into_iter()
            .map(|value| Action { value })
            .collect())
    }
    #[doc = ci_doc!(Browser.poll)]
    fn poll(
        &mut self,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<Vec<Action>> {
        Ok(self
            .value
            .poll(now_ns)
            .map_err(error)?
            .into_iter()
            .map(|value| Action { value })
            .collect())
    }
    #[pyo3(signature=(message, *, input, group=None, now_ns))]
    #[doc = ci_doc!(Browser.feed)]
    fn feed(
        &mut self,
        message: &Bound<'_, PyAny>,
        input: &str,
        group: Option<&Bound<'_, PyAny>>,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<Vec<Action>> {
        let raw = if let Ok(v) = message.extract::<PyRef<'_, crate::messages::SysEx>>() {
            v.value.clone()
        } else {
            extract(message)?.sysex()
        };
        Ok(self
            .value
            .feed(&raw, input, optional_byte(group)?, now_ns)
            .map_err(error)?
            .into_iter()
            .map(|value| Action { value })
            .collect())
    }
    #[pyo3(signature=(*,token,sent,now_ns))]
    #[doc = ci_doc!(Browser.report_send)]
    fn report_send(
        &mut self,
        #[pyo3(from_py_with=uint)] token: u64,
        #[pyo3(from_py_with=crate::ump::boolean)] sent: bool,
        #[pyo3(from_py_with=crate::units::nanoseconds)] now_ns: u64,
    ) -> PyResult<Vec<Action>> {
        Ok(self
            .value
            .report_send(token, sent, now_ns)
            .map_err(error)?
            .into_iter()
            .map(|value| Action { value })
            .collect())
    }
    #[doc = ci_doc!(Browser.stop)]
    fn stop(&mut self, reason: &str) {
        self.value.stop(reason);
    }
    #[doc = ci_doc!(Browser.snapshot)]
    fn snapshot(&self) -> BrowseReport {
        BrowseReport {
            value: self.value.snapshot(),
        }
    }
}
#[doc = ci_doc!(BrowseReport)]
#[pyclass(frozen, module = "middy.ci")]
pub(crate) struct BrowseReport {
    pub(crate) value: middy::ci::BrowseReport,
}
#[pymethods]
impl BrowseReport {
    #[getter]
    #[doc = ci_doc!(BrowseReport.status)]
    fn status(&self) -> &str {
        self.value.status
    }
    #[getter]
    #[doc = ci_doc!(BrowseReport.local_muid)]
    fn local_muid(&self) -> u32 {
        self.value.local_muid
    }
    #[getter]
    #[doc = ci_doc!(BrowseReport.peers)]
    fn peers(&self) -> Vec<Peer> {
        self.value
            .peers
            .iter()
            .cloned()
            .map(|value| Peer { value })
            .collect()
    }
    #[getter]
    #[doc = ci_doc!(BrowseReport.confirmed_actions)]
    fn confirmed_actions(&self) -> u64 {
        self.value.confirmed_actions
    }
    #[getter]
    #[doc = ci_doc!(BrowseReport.uncertain_token)]
    fn uncertain_token(&self) -> Option<u64> {
        self.value.uncertain_token
    }
    #[getter]
    #[doc = ci_doc!(BrowseReport.pending_tokens)]
    fn pending_tokens(&self) -> Vec<u64> {
        self.value.pending_tokens.clone()
    }
    #[getter]
    #[doc = ci_doc!(BrowseReport.diagnostics)]
    fn diagnostics(&self) -> Vec<BrowseDiagnostic> {
        self.value
            .diagnostics
            .iter()
            .cloned()
            .map(|value| BrowseDiagnostic { value })
            .collect()
    }
    #[getter]
    #[doc = ci_doc!(BrowseReport.omitted_diagnostics)]
    fn omitted_diagnostics(&self) -> u64 {
        self.value.omitted_diagnostics
    }
    #[getter]
    #[doc = ci_doc!(BrowseReport.problems)]
    fn problems(&self) -> u64 {
        self.value.problems
    }
    #[getter]
    #[doc = ci_doc!(BrowseReport.reason)]
    fn reason(&self) -> Option<&str> {
        self.value.reason.as_deref()
    }
}
#[doc = ci_doc!(BrowseDiagnostic)]
#[pyclass(frozen, module = "middy.ci")]
struct BrowseDiagnostic {
    value: middy::ci::BrowseDiagnostic,
}
#[pymethods]
impl BrowseDiagnostic {
    #[getter]
    #[doc = ci_doc!(BrowseDiagnostic.kind)]
    fn kind(&self) -> &str {
        &self.value.kind
    }
    #[getter]
    #[doc = ci_doc!(BrowseDiagnostic.peer_muid)]
    fn peer_muid(&self) -> Option<u32> {
        self.value.peer_muid
    }
    #[getter]
    #[doc = ci_doc!(BrowseDiagnostic.token)]
    fn token(&self) -> Option<u64> {
        self.value.token
    }
    #[getter]
    #[doc = ci_doc!(BrowseDiagnostic.reason)]
    fn reason(&self) -> &str {
        &self.value.reason
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Browser>()?;
    m.add_class::<BrowseReport>()?;
    m.add_class::<BrowseDiagnostic>()?;
    m.add("BROADCAST_MUID", model::BROADCAST_MUID)?;
    m.add("MAX_MUID", model::MAX_MUID)?;
    m.add_class::<Address>()?;
    m.add_class::<Header>()?;
    m.add_class::<Identity>()?;
    m.add_class::<DiscoveryInfo>()?;
    m.add_class::<Notice>()?;
    m.add_class::<Discovery>()?;
    m.add_class::<DiscoveryReply>()?;
    m.add_class::<EndpointInquiry>()?;
    m.add_class::<EndpointReply>()?;
    m.add_class::<InvalidateMuid>()?;
    m.add_class::<Ack>()?;
    m.add_class::<Nak>()?;
    m.add_class::<Route>()?;
    m.add_class::<Peer>()?;
    m.add_class::<Action>()?;
    m.add_class::<Observation>()?;
    m.add_class::<Session>()?;
    m.add_function(wrap_pyfunction!(decode, m)?)?;
    Ok(())
}

fn byte_count(value: &Bound<'_, PyAny>) -> PyResult<i64> {
    int(&crate::units::normalize(value, "byte", "integer")?)
}
