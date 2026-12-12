import Darwin
import Foundation

extension HostCapacity {
    /// macOS VM page counts taken at admission time, before opening guest disks.
    public static func read(externalMacGuests: Int?) throws -> Self {
        let host = mach_host_self()
        defer { mach_port_deallocate(mach_task_self_, host) }
        var pageSize: vm_size_t = 0
        var stats = vm_statistics64_data_t()
        var count = mach_msg_type_number_t(MemoryLayout.size(ofValue: stats) / MemoryLayout<integer_t>.size)
        let status = withUnsafeMutablePointer(to: &stats) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { info in
                host_statistics64(host, HOST_VM_INFO64, info, &count)
            }
        }
        guard status == KERN_SUCCESS, host_page_size(host, &pageSize) == KERN_SUCCESS else {
            throw CocoaError(.fileReadUnknown)
        }
        let pages = UInt64(stats.free_count) + UInt64(stats.inactive_count)
        return Self(externalMacGuests: externalMacGuests, availableBytes: pages * UInt64(pageSize))
    }
}
