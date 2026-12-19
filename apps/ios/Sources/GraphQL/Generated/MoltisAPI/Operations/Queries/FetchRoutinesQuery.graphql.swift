// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct FetchRoutinesQuery: GraphQLQuery {
    static let operationName: String = "FetchRoutines"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"query FetchRoutines { cron { __typename list { __typename id name enabled deleteAfterRun sessionTarget createdAtMs updatedAtMs } status { __typename running jobCount enabledCount nextRunAtMs } } channels { __typename list { __typename name type status accountId } senders { __typename senders { __typename peerId senderName username messageCount lastSeen allowed otpPending { __typename code expiresAt } } } } mcp { __typename list { __typename name displayName enabled status transport toolCount } } }"#
      ))

    public init() {}

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.QueryRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("cron", Cron.self),
        .field("channels", Channels.self),
        .field("mcp", Mcp.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        FetchRoutinesQuery.Data.self
      ] }

      /// Cron job queries.
      var cron: Cron { __data["cron"] }
      /// Channel queries.
      var channels: Channels { __data["channels"] }
      /// MCP server queries.
      var mcp: Mcp { __data["mcp"] }

      /// Cron
      ///
      /// Parent Type: `CronQuery`
      nonisolated struct Cron: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.CronQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("list", [List].self),
          .field("status", Status.self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchRoutinesQuery.Data.Cron.self
        ] }

        /// List all cron jobs.
        var list: [List] { __data["list"] }
        /// Get cron status.
        var status: Status { __data["status"] }

        /// Cron.List
        ///
        /// Parent Type: `CronJob`
        nonisolated struct List: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.CronJob }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("id", String?.self),
            .field("name", String?.self),
            .field("enabled", Bool?.self),
            .field("deleteAfterRun", Bool?.self),
            .field("sessionTarget", String?.self),
            .field("createdAtMs", Int?.self),
            .field("updatedAtMs", Int?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchRoutinesQuery.Data.Cron.List.self
          ] }

          var id: String? { __data["id"] }
          var name: String? { __data["name"] }
          var enabled: Bool? { __data["enabled"] }
          var deleteAfterRun: Bool? { __data["deleteAfterRun"] }
          var sessionTarget: String? { __data["sessionTarget"] }
          var createdAtMs: Int? { __data["createdAtMs"] }
          var updatedAtMs: Int? { __data["updatedAtMs"] }
        }

        /// Cron.Status
        ///
        /// Parent Type: `CronStatus`
        nonisolated struct Status: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.CronStatus }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("running", Bool?.self),
            .field("jobCount", Int?.self),
            .field("enabledCount", Int?.self),
            .field("nextRunAtMs", Int?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchRoutinesQuery.Data.Cron.Status.self
          ] }

          var running: Bool? { __data["running"] }
          var jobCount: Int? { __data["jobCount"] }
          var enabledCount: Int? { __data["enabledCount"] }
          var nextRunAtMs: Int? { __data["nextRunAtMs"] }
        }
      }

      /// Channels
      ///
      /// Parent Type: `ChannelQuery`
      nonisolated struct Channels: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.ChannelQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("list", [List].self),
          .field("senders", Senders.self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchRoutinesQuery.Data.Channels.self
        ] }

        /// List all channels.
        var list: [List] { __data["list"] }
        /// List pending channel senders.
        var senders: Senders { __data["senders"] }

        /// Channels.List
        ///
        /// Parent Type: `ChannelInfo`
        nonisolated struct List: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.ChannelInfo }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("name", String?.self),
            .field("type", String?.self),
            .field("status", String?.self),
            .field("accountId", String?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchRoutinesQuery.Data.Channels.List.self
          ] }

          var name: String? { __data["name"] }
          var type: String? { __data["type"] }
          var status: String? { __data["status"] }
          var accountId: String? { __data["accountId"] }
        }

        /// Channels.Senders
        ///
        /// Parent Type: `ChannelSendersResult`
        nonisolated struct Senders: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.ChannelSendersResult }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("senders", [Sender].self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchRoutinesQuery.Data.Channels.Senders.self
          ] }

          var senders: [Sender] { __data["senders"] }

          /// Channels.Senders.Sender
          ///
          /// Parent Type: `ChannelSender`
          nonisolated struct Sender: MoltisAPI.SelectionSet {
            let __data: DataDict
            init(_dataDict: DataDict) { __data = _dataDict }

            static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.ChannelSender }
            static var __selections: [ApolloAPI.Selection] { [
              .field("__typename", String.self),
              .field("peerId", String?.self),
              .field("senderName", String?.self),
              .field("username", String?.self),
              .field("messageCount", Int?.self),
              .field("lastSeen", Int?.self),
              .field("allowed", Bool?.self),
              .field("otpPending", OtpPending?.self),
            ] }
            static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
              FetchRoutinesQuery.Data.Channels.Senders.Sender.self
            ] }

            var peerId: String? { __data["peerId"] }
            var senderName: String? { __data["senderName"] }
            var username: String? { __data["username"] }
            var messageCount: Int? { __data["messageCount"] }
            var lastSeen: Int? { __data["lastSeen"] }
            var allowed: Bool? { __data["allowed"] }
            var otpPending: OtpPending? { __data["otpPending"] }

            /// Channels.Senders.Sender.OtpPending
            ///
            /// Parent Type: `ChannelOtpPending`
            nonisolated struct OtpPending: MoltisAPI.SelectionSet {
              let __data: DataDict
              init(_dataDict: DataDict) { __data = _dataDict }

              static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.ChannelOtpPending }
              static var __selections: [ApolloAPI.Selection] { [
                .field("__typename", String.self),
                .field("code", String?.self),
                .field("expiresAt", Int?.self),
              ] }
              static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
                FetchRoutinesQuery.Data.Channels.Senders.Sender.OtpPending.self
              ] }

              var code: String? { __data["code"] }
              var expiresAt: Int? { __data["expiresAt"] }
            }
          }
        }
      }

      /// Mcp
      ///
      /// Parent Type: `McpQuery`
      nonisolated struct Mcp: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.McpQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("list", [List].self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchRoutinesQuery.Data.Mcp.self
        ] }

        /// List MCP servers.
        var list: [List] { __data["list"] }

        /// Mcp.List
        ///
        /// Parent Type: `McpServer`
        nonisolated struct List: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.McpServer }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("name", String?.self),
            .field("displayName", String?.self),
            .field("enabled", Bool?.self),
            .field("status", String?.self),
            .field("transport", String?.self),
            .field("toolCount", Int?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchRoutinesQuery.Data.Mcp.List.self
          ] }

          var name: String? { __data["name"] }
          var displayName: String? { __data["displayName"] }
          var enabled: Bool? { __data["enabled"] }
          var status: String? { __data["status"] }
          var transport: String? { __data["transport"] }
          var toolCount: Int? { __data["toolCount"] }
        }
      }
    }
  }

}